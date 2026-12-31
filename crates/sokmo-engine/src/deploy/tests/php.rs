//! Laravel PHP sites: the scripts run against a temporary directory and a stand-in for the agent.

use super::*;
use crate::laravel_php::ReleaseTask;

/// The agent runs release tasks. This one logs each request and does what the real task leaves
/// behind. A file `fail-<task>` makes the task fail.
const AGENT: &str = r#"#!/bin/sh
echo "agent $*" >> "$LAB/log"
case "$1 $2" in
  'unit 1') [ ! -f "$LAB/fail-$3-$4" ] || { cat "$LAB/fail-$3-$4" >&2; exit 1; }; exit 0 ;;
  'site release') while [ -f "$LAB/agent-waits" ]; do : > "$LAB/agent-asked"; sleep 0.05; done ;;
  'build take') cat "$LAB/built"; exit 0 ;;
  'build drop') rm -f "$LAB/built"; exit 0 ;;
  'site command')
    echo "own: $(cat)" >> "$LAB/log"
    [ ! -f "$LAB/fail-own" ] || { echo 'own says no' >&2; exit 1; }
    exit 0 ;;
  'site try')
    [ ! -f "$LAB/fail-try" ] || { echo 'Error: the trial broke' >&2; exit 1; }
    cat "$LAB/trial" 2>/dev/null || echo '{"trial":"asked","since":5,"pages":[{"path":"/up","status":200,"passed":true}]}'
    exit 0 ;;
  'site diagnose') cat "$LAB/diagnosis" 2>/dev/null || exit 9; exit 0 ;;
  *) exit 9 ;;
esac
folder=$4
[ "$folder" != current ] || folder=$(basename "$(readlink "$LAB/site/current")")
cd "$LAB/site/releases/$folder" || exit 9
if [ -f "$LAB/fail-$5" ]; then
  [ ! -s "$LAB/fail-$5" ] || exit 1
  echo 'In Something.php line 7:'
  echo "$5 says no"
  echo
  exit 1
fi
case "$5" in
  migrate) cat "$LAB/migrates" 2>/dev/null || true; [ ! -e bootstrap/cache/config.migrate.php ] || echo 'migrated with an old configuration' >> "$LAB/log" ;;
  optimize) cat .env > bootstrap/cache/config.php; echo 'sokmo:switched_at=1' ;;
  link) ln -sfn "$(cat "$LAB/link-to" 2>/dev/null || echo "$LAB/site/shared/storage/app/public")" public/storage ;;
esac
"#;

/// macOS has no `realpath -m`.
const REALPATH: &str = r#"#!/bin/sh
if /usr/bin/realpath -m / >/dev/null 2>&1; then exec /usr/bin/realpath "$@"; fi
while [ "$1" = -m ] || [ "$1" = -- ]; do shift; done
exec python3 -Ic 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$1"
"#;

pub(super) fn lab(name: &str) -> Lab {
    let lab = Lab::new(name);
    let root = lab.root.display();
    write_exec(&lab.root.join("bin/agent"), &AGENT.replace("$LAB", &root.to_string()));
    write_exec(&lab.root.join("bin/realpath"), REALPATH);
    write_exec(
        &lab.root.join("bin/setfacl"),
        &format!("#!/bin/sh\necho \"setfacl $*\" >> '{root}/log'\n"),
    );
    // sudo -n [-u site_1 /usr/bin/dash] ..., as the agent's login may use it.
    write_exec(
        &lab.root.join("bin/sudo"),
        "#!/bin/sh\nshift\ncase \"$1\" in\n  -u) shift 3; exec sh \"$@\" ;;\n  /usr/sbin/sokmo-agent) shift; exec agent \"$@\" ;;\nesac\nexit 9\n",
    );
    lab
}

impl Lab {
    /// A small Laravel release. `change` edits it before it is packed.
    pub(super) fn php_release(&self, n: usize, change: impl Fn(&Path)) -> Release {
        let staging = self.root.join("staging").join(sha(n));
        for dir in ["public/build", "vendor/composer", "bootstrap/cache", "storage/logs"] {
            std::fs::create_dir_all(staging.join(dir)).unwrap();
        }
        for file in [
            "artisan",
            "vendor/autoload.php",
            "public/index.php",
            "public/build/app.js",
            // A build that ran `optimize` packs its own configuration.
            "bootstrap/cache/config.php",
        ] {
            std::fs::write(staging.join(file), sha(n)).unwrap();
        }
        change(&staging);
        self.artifact(&sha(n), Runtime::Php, false)
    }

    fn php_plan(&self, release: Release) -> DeployPlan {
        self.plan_as("sokmo", Runtime::Php, release, fast())
    }

    pub(super) async fn deploy_php(&self, n: usize, status: u16) -> (DeployOutcome, Vec<StepEvent>) {
        let plan = self.php_plan(self.php_release(n, |_| {}));
        self.run_php(&plan, status).await
    }

    pub(super) async fn run_php(&self, plan: &DeployPlan, status: u16) -> (DeployOutcome, Vec<StepEvent>) {
        let mut events = Vec::new();
        let health = FakeHealthChecker::always(status);
        let outcome = run_deploy(plan, &self.runner(), &health, &mut |e| events.push(e)).await;
        (outcome, events)
    }

    pub(super) fn flag(&self, name: &str) {
        std::fs::write(self.root.join(name), "").unwrap();
    }

    /// What the agent was asked since the last call, without the site's number.
    pub(super) fn asked(&self) -> Vec<String> {
        let log = self.log();
        std::fs::write(self.root.join("log"), "").unwrap();
        log.lines()
            .filter_map(|line| line.strip_prefix("agent "))
            .map(|line| line.replace("site release 1 ", "").replace("unit 1 ", ""))
            .collect()
    }
}

pub(super) fn succeeded(outcome: &DeployOutcome) -> bool {
    matches!(outcome, DeployOutcome::Succeeded { .. })
}

/// The deploy stopped at `step`, and the live release was not touched.
pub(super) fn stopped(outcome: &DeployOutcome, at: &str) -> String {
    match outcome {
        DeployOutcome::Failed {
            step,
            reason,
            live: LiveRelease::Unchanged,
            ..
        } if *step == at => reason.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_steps_are_those_of_every_other_site() {
    let plan = |runtime| DeployPlan::new(&server("sokmo"), site(runtime), release(NEW), fast()).unwrap();
    let (php, rust) = (plan(Runtime::Php), plan(Runtime::Rust));
    let keys = |plan: &DeployPlan| plan.steps().iter().map(|s| (s.position, s.key)).collect::<Vec<_>>();
    assert_eq!(keys(&php), keys(&rust));
    assert_eq!(
        php.steps()[2].command,
        "php8.5 artisan migrate --force; php8.5 artisan optimize; php8.5 artisan storage:link --force"
    );
    for command in php.commands().map(|step| &step.command) {
        assert!(!command.script.contains("example-app\" "), "{}", command.script);
        let changes = command.script.replace("systemctl is-active", "");
        assert!(!changes.contains("systemctl"), "{}", command.script);
    }
}

#[tokio::test]
async fn a_release_is_checked_migrated_and_cached_before_the_switch() {
    let lab = lab("php");
    let (outcome, events) = lab.deploy_php(1, 200).await;
    assert!(succeeded(&outcome), "{outcome:?} {events:#?}");
    let log = lab.log();
    assert!(!log.contains("old configuration"), "{log}");
    let release = format!("releases/{}", sha(1));
    assert!(log.contains(&format!("setfacl -m u:caddy:x -- {release}\n")), "{log}");
    assert!(log.contains(&format!("setfacl -R -m u:caddy:rX,d:u:caddy:rx -- {release}/public\n")));
    let new = sha(1);
    assert_eq!(
        lab.asked(),
        [
            &format!("{new} check"),
            &format!("{new} migrate"),
            &format!("{new} optimize"),
            &format!("{new} link"),
            "restart workers",
            "start web",
            "current interrupt",
            // Only a healthy release empties the cache of the one before it.
            "reload web",
        ]
    );
    assert_eq!(lab.current(), release);
    let env = std::fs::read_to_string(lab.root.join("site/shared/.env")).unwrap();
    let key = env
        .lines()
        .find_map(|line| line.strip_prefix("APP_KEY=base64:"))
        .unwrap();
    assert_eq!((key.len(), key.ends_with('=')), (44, true), "32 bytes");
    assert!(!format!("{events:?}").contains(key));

    // The same key, and a second release with the same steps.
    let (outcome, _) = lab.deploy_php(2, 200).await;
    assert!(succeeded(&outcome), "{outcome:?}");
    assert_eq!(std::fs::read_to_string(lab.root.join("site/shared/.env")).unwrap(), env);
}

/// The agent migrates with a file of its own for the cached configuration, which must not exist.
#[tokio::test]
async fn the_live_release_migrates_with_the_new_settings_and_keeps_its_cache_until_then() {
    let lab = lab("php-again");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    let env = lab.root.join("site/shared/.env");
    let changed = std::fs::read_to_string(&env).unwrap() + "APP_NAME=Changed\n";
    std::fs::write(&env, changed).unwrap();
    let cache = lab.root.join("site/current/bootstrap/cache");
    // A migration can have cached the configuration itself.
    std::fs::write(cache.join("config.migrate.php"), "old").unwrap();

    lab.flag("fail-migrate");
    stopped(&lab.deploy_php(1, 200).await.0, "migrate");
    let cached = || std::fs::read_to_string(cache.join("config.php")).unwrap();
    assert!(!cached().contains("APP_NAME=Changed"), "visitors still use it");

    std::fs::remove_file(lab.root.join("fail-migrate")).unwrap();
    std::fs::write(cache.join("config.migrate.php"), "old").unwrap();
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    assert!(!lab.log().contains("old configuration"), "{}", lab.log());
    assert!(cached().contains("APP_NAME=Changed"));
}

#[tokio::test]
async fn a_command_that_fails_without_a_word_gets_no_reason_from_the_one_before() {
    let lab = lab("php-silent");
    std::fs::write(lab.root.join("migrates"), "   INFO  Nothing to migrate.\n").unwrap();
    std::fs::write(lab.root.join("fail-optimize"), "silent").unwrap();
    let (outcome, events) = lab.deploy_php(1, 200).await;
    assert_eq!(
        stopped(&outcome, "migrate"),
        "php artisan optimize failed. php artisan migrate ended well before it."
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, StepEvent::NextCommand { .. }))
            .count(),
        2
    );
    // The whole output is in the log.
    assert!(events.iter().any(|event| matches!(
        event,
        StepEvent::Output { line, .. } if line.text.contains("Nothing to migrate.")
    )));
}

#[tokio::test]
async fn the_migration_step_names_the_command_that_failed() {
    for (task, sentence) in [
        ("migrate", "A migration of the new release failed."),
        (
            "optimize",
            "php artisan optimize failed. php artisan migrate ended well before it.",
        ),
        (
            "link",
            "php artisan storage:link failed. php artisan migrate ended well before it.",
        ),
    ] {
        let lab = lab("php-migration");
        lab.flag(&format!("fail-{task}"));
        let (outcome, events) = lab.deploy_php(1, 200).await;
        let reason = stopped(&outcome, "migrate");
        assert!(reason.starts_with(sentence), "{reason}");
        let saved = events.iter().find_map(|event| match event {
            StepEvent::FailedCommand { command, .. } => crate::deploy::migration_failure(command),
            _ => None,
        });
        assert_eq!(saved, Some(sentence));
        assert!(reason.ends_with(&format!(": {task} says no")), "{reason}");
        assert!(events.iter().any(|event| matches!(
            event,
            StepEvent::Finished { key: "migrate", message: Some(message), .. } if message == &reason
        )));
    }
}

#[tokio::test]
async fn every_failure_before_the_switch_leaves_the_old_release_serving() {
    let lab = lab("php-before");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    let cases = [
        ("check", "link_shared", vec!["check"]),
        ("migrate", "migrate", vec!["check", "migrate"]),
        ("optimize", "migrate", vec!["check", "migrate", "optimize"]),
        ("link", "migrate", vec!["check", "migrate", "optimize", "link"]),
    ];
    for (n, (task, step, ran)) in (2..).zip(cases) {
        lab.asked();
        let flag = format!("fail-{task}");
        lab.flag(&flag);
        let (outcome, events) = lab.deploy_php(n, 200).await;
        let reason = stopped(&outcome, step);
        assert!(reason.ends_with(&format!(": {task} says no")), "{task}: {reason}");
        assert!(format!("{events:?}").contains("In Something.php line 7:"), "{task}");
        let ran: Vec<_> = ran.iter().map(|task| format!("{} {task}", sha(n))).collect();
        assert_eq!(lab.asked(), ran, "{task}: nothing else ran, and no unit was touched");
        assert_eq!(lab.current(), format!("releases/{}", sha(1)), "{task}");
        std::fs::remove_file(lab.root.join(flag)).unwrap();
        // The next try of the same release goes through.
        let (outcome, _) = lab.deploy_php(n, 200).await;
        assert!(succeeded(&outcome), "{task}: {outcome:?}");
        assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    }
}

#[tokio::test]
async fn an_artifact_that_is_not_a_laravel_release_is_refused() {
    let lab = lab("php-artifact");
    let remove = |file: &'static str| move |dir: &Path| std::fs::remove_file(dir.join(file)).unwrap();
    type Change = Box<dyn Fn(&Path)>;
    let cases: Vec<(Change, &str)> = vec![
        (Box::new(remove("artisan")), "no artisan"),
        (Box::new(remove("vendor/autoload.php")), "no vendor/autoload.php"),
        (Box::new(remove("public/index.php")), "no public/index.php"),
        (
            Box::new(|dir| {
                std::fs::rename(dir.join("public"), dir.join("web")).unwrap();
                std::os::unix::fs::symlink("web", dir.join("public")).unwrap();
            }),
            "public in the artifact is a link",
        ),
        (
            Box::new(|dir| {
                let made = std::process::Command::new("mkfifo")
                    .arg(dir.join("public/pipe"))
                    .status();
                assert!(made.unwrap().success());
            }),
            "not plain files",
        ),
    ];
    for (n, (change, says)) in (1..).zip(cases) {
        let plan = lab.php_plan(lab.php_release(n, change));
        let reason = stopped(&lab.run_php(&plan, 200).await.0, "download");
        assert!(reason.contains(says), "{reason}");
        assert!(lab.releases().is_empty());
        assert_eq!(hidden_entries(&lab.root.join("site/releases")), Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_release_with_a_link_out_of_the_site_is_refused() {
    let lab = lab("php-links");
    std::fs::write(lab.root.join("secret"), "").unwrap();
    let secret = lab.root.join("secret").display().to_string();
    let cases = [
        ("public/cert", secret.clone()),
        ("public/build/up", "../../../../../secret".into()),
        ("public/missing", "/nowhere/at/all".into()),
        ("public/root", "/".into()),
        // PHP could move this one into public/.
        ("vendor/composer/later", secret),
        ("public/sokmo:switched\nx", "/etc".into()),
        // No error of a write.
        ("public/disk full.txt", "/etc".into()),
        ("public/No space left on device", "/etc".into()),
    ];
    let count = cases.len();
    for (n, (link, to)) in (1..).zip(cases) {
        let release = lab.php_release(n, |dir| std::os::unix::fs::symlink(&to, dir.join(link)).unwrap());
        let (outcome, events) = lab.run_php(&lab.php_plan(release), 200).await;
        let reason = stopped(&outcome, "link_shared");
        assert!(reason.contains("leads out of the site"), "{link}: {reason}");
        let named = link.replace('\n', "");
        assert!(format!("{events:?}").contains(&named), "{link} {events:#?}");
        assert!(lab.asked().is_empty(), "{link}: no code of the release ran");
    }
    // Links inside the site are fine, such as those Composer makes in vendor/bin.
    let release = lab.php_release(count + 1, |dir| {
        std::os::unix::fs::symlink("../index.php", dir.join("public/build/inside")).unwrap();
        std::os::unix::fs::symlink("../vendor/autoload.php", dir.join("bootstrap/tool")).unwrap();
    });
    let (outcome, _) = lab.run_php(&lab.php_plan(release), 200).await;
    assert!(succeeded(&outcome), "{outcome:?}");
}

#[tokio::test]
async fn an_env_that_the_site_cannot_read_is_never_replaced() {
    let lab = lab("php-unreadable-env");
    std::fs::write(lab.root.join("site/shared/.env"), LIVE_ENV).unwrap();
    if !env_is_unreadable(&lab) {
        return;
    }
    let (outcome, _) = lab.deploy_php(1, 200).await;
    assert_eq!(shared_after(&lab), (LIVE_ENV.to_owned(), vec![".env".to_owned()]));
    let reason = stopped(&outcome, "link_shared");
    assert!(reason.contains(UNREADABLE_ENV), "{reason}");
    assert!(lab.asked().is_empty(), "no code of the release ran");
}

/// The app's own configuration names the links `storage:link` makes.
#[tokio::test]
async fn a_link_out_of_the_site_made_by_the_app_stops_the_switch() {
    let lab = lab("php-made-link");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    std::fs::write(lab.root.join("link-to"), "/etc").unwrap();
    let (outcome, _) = lab.deploy_php(2, 200).await;
    let reason = stopped(&outcome, "switch");
    assert!(reason.contains("leads out of the site"), "{reason}");
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    lab.asked();

    // Nor can a rollback bring it back.
    let plan = RollbackPlan::new(&server("sokmo"), lab.site(Runtime::Php), &sha(2), fast()).unwrap();
    let outcome = run_rollback(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(
        matches!(outcome, RollbackOutcome::Failed { switched: false, .. }),
        "{outcome:?}"
    );
    assert!(lab.asked().is_empty());
}

#[tokio::test]
async fn an_unhealthy_release_goes_back_to_the_previous_one_with_fresh_caches() {
    let lab = lab("php-unhealthy");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    // The environment changed since the first release cached it.
    let env = lab.root.join("site/shared/.env");
    let changed = std::fs::read_to_string(&env).unwrap() + "APP_NAME=Changed\n";
    std::fs::write(&env, changed).unwrap();
    lab.asked();

    let (outcome, _) = lab.deploy_php(2, 500).await;
    assert!(
        matches!(&outcome, DeployOutcome::RolledBack { step: "health_check", restored, .. } if *restored == sha(1)),
        "{outcome:?}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    let asked: Vec<_> = lab
        .asked()
        .into_iter()
        .filter(|line| !line.contains("diagnose"))
        .collect();
    let old = format!("{} optimize", sha(1));
    assert_eq!(
        asked[asked.len() - 4..],
        [&old, "restart workers", "reload web", "current interrupt"]
    );
    assert_eq!(
        asked.iter().filter(|line| *line == "reload web").count(),
        1,
        "{asked:?}"
    );
    let cached = lab.root.join("site/current/bootstrap/cache/config.php");
    assert!(std::fs::read_to_string(cached).unwrap().contains("APP_NAME=Changed"));

    // Its cache is not worth staying on the broken release.
    lab.flag("fail-optimize");
    let plan = lab.php_plan(lab.php_release(3, |_| {}));
    let script = plan.rollback_command(&sha(1)).unwrap();
    let mut running = lab.runner().run(&script).await.unwrap();
    while running.next_line().await.is_some() {}
    assert!(running.wait().await.unwrap().success());
}

/// The agent runs Artisan in a unit of its own, which goes on without the connection of the deploy.
#[tokio::test]
async fn a_release_stays_while_artisan_can_still_run_in_it() {
    let lab = lab("php-artisan");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    lab.flag("fail-migrate");
    lab.flag("artisan-runs");
    for n in 2..=4 {
        stopped(&lab.deploy_php(n, 200).await.0, "migrate");
    }
    assert_eq!(lab.releases(), [sha(1), sha(2), sha(3), sha(4)]);
    std::fs::remove_file(lab.root.join("artisan-runs")).unwrap();
    stopped(&lab.deploy_php(5, 200).await.0, "migrate");
    assert_eq!(lab.releases(), [sha(1), sha(4), sha(5)]);

    // Nor is it replaced when a file of it is gone.
    let release = lab.root.join("site/releases").join(sha(5));
    lab.flag("artisan-runs");
    std::fs::remove_file(release.join("artisan")).unwrap();
    let why = stopped(&lab.deploy_php(5, 200).await.0, "download");
    assert!(why.contains("Another command of this site is still running."), "{why}");
    assert!(!release.join("artisan").exists());
    std::fs::remove_file(lab.root.join("artisan-runs")).unwrap();
    stopped(&lab.deploy_php(5, 200).await.0, "migrate");
    assert!(release.join("artisan").exists());
}

/// The agent can wait for another site before it starts Artisan. Without the connection of the rollback,
/// nothing else shows that `current` will still change.
#[tokio::test]
async fn nobody_reads_the_live_release_while_a_rollback_waits_for_the_agent() {
    let lab = lab("php-waits");
    for n in 1..=2 {
        assert!(succeeded(&lab.deploy_php(n, 200).await.0));
    }
    let site = lab.site(Runtime::Php);
    let rests = || {
        let script = format!("set -eu\ncd '{}'\n{}\n", site.base_dir, live_rests(&site));
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", &script])
            .env("PATH", &lab.path)
            .status()
            .unwrap()
            .success()
    };
    let plan = RollbackPlan::new(&server("sokmo"), lab.site(Runtime::Php), &sha(1), fast()).unwrap();
    let switch = plan.command(keys::SWITCH).clone();
    assert!(
        switch.timeout + Duration::from_secs(10) < Duration::from_secs(15 * 60),
        "the mark lasts as long"
    );
    assert!(rests());

    lab.flag("agent-waits");
    let asked = lab.root.join("agent-asked");
    let back = async { run_rollback(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await };
    let look = async {
        until("the rollback", || asked.exists()).await;
        let seen = rests();
        std::fs::remove_file(lab.root.join("agent-waits")).unwrap();
        seen
    };
    let (back, seen) = tokio::join!(back, look);
    assert!(!seen, "the rollback still waits");
    assert!(matches!(back, RollbackOutcome::Succeeded { .. }), "{back:?}");
    assert!(rests());

    // A rollback that ended on its way says nothing for more than 15 minutes.
    lab.flag("fail-optimize");
    run_rollback(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await;
    assert!(!rests());
    let mark = std::fs::File::open(lab.root.join("site/releases/.sokmo-going-back")).unwrap();
    for (minutes, over) in [(14, false), (16, true)] {
        mark.set_modified(std::time::SystemTime::now() - Duration::from_secs(minutes * 60))
            .unwrap();
        assert_eq!(rests(), over, "after {minutes} minutes");
    }
}

#[tokio::test]
async fn a_manual_rollback_prepares_the_release_before_it_switches() {
    let lab = lab("php-manual");
    for n in 1..=2 {
        assert!(succeeded(&lab.deploy_php(n, 200).await.0));
    }
    let roll_back = async |n: usize| {
        lab.asked();
        let plan = RollbackPlan::new(&server("sokmo"), lab.site(Runtime::Php), &sha(n), fast()).unwrap();
        run_rollback(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await
    };
    // Another PHP version, or an extension that was removed since.
    for task in ["check", "optimize"] {
        lab.flag(&format!("fail-{task}"));
        let outcome = roll_back(1).await;
        assert!(
            matches!(
                &outcome,
                RollbackOutcome::Failed {
                    step: "switch",
                    switched: false,
                    interrupted: false,
                    ..
                }
            ),
            "{task}: {outcome:?}"
        );
        assert_eq!(lab.current(), format!("releases/{}", sha(2)), "{task}");
        assert!(lab.asked().iter().all(|line| !line.contains("web")), "{task}");
        std::fs::remove_file(lab.root.join(format!("fail-{task}"))).unwrap();
    }

    let outcome = roll_back(1).await;
    assert_eq!(
        outcome,
        RollbackOutcome::Succeeded {
            sha: sha(1),
            previous: Some(sha(2))
        }
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    let old = sha(1);
    assert_eq!(
        lab.asked(),
        [
            &format!("{old} check"),
            &format!("{old} optimize"),
            "restart workers",
            "reload web",
            "current interrupt",
        ]
    );
    let gone = roll_back(9).await;
    assert!(
        matches!(gone, RollbackOutcome::Failed { switched: false, .. }),
        "{gone:?}"
    );
    assert!(lab.asked().is_empty());
}

/// Neither says anything about the new release, which is live and healthy by then.
#[tokio::test]
async fn a_failed_reload_or_signal_is_a_warning() {
    let lab = lab("php-warnings");
    lab.flag("fail-reload-web");
    lab.flag("fail-interrupt");
    let (outcome, events) = lab.deploy_php(1, 200).await;
    assert!(succeeded(&outcome), "{outcome:?}");
    let events = format!("{events:?}");
    assert!(events.contains("the web server did not reload"), "{events}");
    assert!(events.contains("schedule:interrupt failed"), "{events}");
}

/// PHP would answer nothing after its next start. So the old release goes on, and the deploy says why.
#[tokio::test]
async fn a_reload_without_the_check_of_files_is_a_failed_deploy() {
    let lab = lab("php-no-check");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    let why = format!(
        "Error: {} /etc/x.php: No space left on device",
        crate::uploads::UNUSABLE
    );
    std::fs::write(lab.root.join("fail-reload-web"), &why).unwrap();
    let (outcome, _) = lab.deploy_php(2, 200).await;
    // The way back asks for the same reload. The PHP that runs has the old release, so it goes on without.
    let DeployOutcome::RolledBack {
        step,
        reason,
        restored_healthy: true,
        ..
    } = &outcome
    else {
        panic!("{outcome:?}")
    };
    assert_eq!(*step, keys::HEALTH_CHECK);
    assert!(
        reason.contains("PHP did not reload") && reason.contains("No space left"),
        "{reason}"
    );
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

/// Somebody chose the older release, and the PHP that runs serves it too.
#[tokio::test]
async fn a_rollback_goes_on_without_the_check_of_files_and_with_no_other_error() {
    let lab = lab("php-rollback-no-check");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    assert!(succeeded(&lab.deploy_php(2, 200).await.0));
    let roll_back = async |why: &str| {
        std::fs::write(lab.root.join("fail-reload-web"), why).unwrap();
        let plan = RollbackPlan::new(&server("sokmo"), lab.site(Runtime::Php), &sha(1), fast()).unwrap();
        run_rollback(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await
    };
    let outcome = roll_back("Error: the job for the unit failed").await;
    assert!(matches!(outcome, RollbackOutcome::Failed { .. }), "{outcome:?}");
    let outcome = roll_back(&format!("Error: {} /etc/x.php", crate::uploads::UNUSABLE)).await;
    assert!(matches!(outcome, RollbackOutcome::Succeeded { .. }), "{outcome:?}");
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
}

/// The app prints what it likes, and the engine reads its own lines from the same output.
#[tokio::test]
async fn the_apps_output_cannot_pass_for_the_engines_own_lines() {
    let lab = lab("php-control");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    let plan = RollbackPlan::new(&server("sokmo"), lab.site(Runtime::Php), &sha(1), fast()).unwrap();
    let mut running = lab.runner().run(plan.command(keys::SWITCH)).await.unwrap();
    let mut first = None;
    while let Some(line) = running.next_line().await {
        if line.stream == crate::runner::OutputStream::Stdout && line.text.starts_with("sokmo:switched_at=") {
            first.get_or_insert(line.text);
        }
    }
    assert_ne!(first.as_deref(), Some("sokmo:switched_at=1"));
    assert!(first.is_some());
}

#[tokio::test]
async fn saving_the_environment_caches_it_before_the_reload() {
    let lab = lab("php-env");
    assert!(succeeded(&lab.deploy_php(1, 200).await.0));
    lab.asked();
    let command = crate::agent::restart_environment(&lab.site(Runtime::Php));
    let run = async || {
        let mut running = lab.runner().run(&command).await.unwrap();
        while running.next_line().await.is_some() {}
        running.wait().await.unwrap().success()
    };
    assert!(run().await);
    assert_eq!(lab.asked(), ["current optimize", "restart environment"]);
    // A configuration that does not load must not reach the running site.
    lab.flag("fail-optimize");
    assert!(!run().await);
    assert_eq!(lab.asked(), ["current optimize"]);

    let rust = crate::agent::restart_environment(&site(Runtime::Rust));
    assert_eq!(rust.script, "sudo -n /usr/sbin/sokmo-agent unit 1 restart environment");
}

/// Runs the real check where this machine has PHP.
#[test]
fn the_check_names_what_the_server_lacks() {
    let lab = Lab::new("php-check");
    let check = |json: &str, platform: &str| {
        let dir = lab.root.join("site");
        std::fs::create_dir_all(dir.join("vendor/composer")).unwrap();
        std::fs::write(
            dir.join("composer.json"),
            r#"{"require":{"php":"^8.3","ext-json":"*"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("vendor/composer/installed.json"), json).unwrap();
        std::fs::write(dir.join("vendor/composer/platform_check.php"), platform).unwrap();
        let output = std::process::Command::new("php")
            .args(ReleaseTask::Check.args())
            .current_dir(&dir)
            .output()
            .ok()?;
        let errors = String::from_utf8_lossy(&output.stderr).into_owned();
        Some((
            output.status.success(),
            errors.trim_end().lines().last().unwrap_or_default().to_owned(),
        ))
    };
    let Some(fine) = check(r#"{"packages":[{"require":{"ext-JSON":"*","ext-pcre":"*"}}]}"#, "<?php") else {
        eprintln!("skipped: no php");
        return;
    };
    assert!(fine.0, "{}", fine.1);
    let missing = r#"{"packages":[{"name":"acme/a","require":{"ext-acme":"*","ext-shop":"*"}},
        {"name":"acme/polyfill","provide":{"ext-shop":"*"}}]}"#;
    let (passed, says) = check(missing, "<?php").unwrap();
    assert!(!passed && says.ends_with("does not have: acme."), "{says}");
    let newer = "<?php throw new RuntimeException('Your Composer dependencies require a PHP version \">= 9.0.0\".');";
    let (passed, says) = check(r#"{"packages":[]}"#, newer).unwrap();
    assert!(!passed && says.contains(">= 9.0.0"), "{says}");
    assert!(crate::laravel_php::needs_newer(&says) && crate::laravel_php::missing(&says).is_empty());

    // Composer's check also stops at extensions. One answer names everything.
    let (passed, says) = check(missing, newer).unwrap();
    assert!(!passed && crate::laravel_php::needs_newer(&says), "{says}");
    assert_eq!(crate::laravel_php::missing(&says), ["acme"]);
    let older = "<?php trigger_error('Your Composer dependencies require a PHP version \">= 9.0.0\".', E_USER_ERROR);";
    let (passed, says) = check(missing, older).unwrap();
    assert!(!passed && crate::laravel_php::needs_newer(&says), "{says}");
    assert_eq!(crate::laravel_php::missing(&says), ["acme"]);
}

/// The change checked the live release only. A kept one was built for the old version.
#[tokio::test]
async fn a_rollback_after_a_change_of_version_stays_on_the_new_one() {
    let lab = lab("php-changed");
    for n in 1..=2 {
        assert!(succeeded(&lab.deploy_php(n, 200).await.0));
    }
    lab.asked();
    let mut site = lab.site(Runtime::Php);
    site.php = Some(crate::php::PhpVersion::V8_6);
    let plan = RollbackPlan::new(&server("sokmo"), site, &sha(1), fast()).unwrap();
    let roll_back = async || run_rollback(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |_| {}).await;

    // The kept release cannot run on it: the live one stays, and the reason is the check's own.
    lab.flag("fail-check");
    let outcome = roll_back().await;
    let RollbackOutcome::Failed {
        switched: false,
        reason,
        ..
    } = &outcome
    else {
        panic!("{outcome:?}")
    };
    assert!(reason.ends_with("check says no"), "{reason}");
    assert_eq!(lab.current(), format!("releases/{}", sha(2)));
    assert_eq!(lab.asked(), [format!("{} check", sha(1))], "nothing else ran");

    // It can: its caches are written again, by the version the agent has for the site.
    std::fs::remove_file(lab.root.join("fail-check")).unwrap();
    assert!(matches!(roll_back().await, RollbackOutcome::Succeeded { .. }));
    assert_eq!(lab.current(), format!("releases/{}", sha(1)));
    let asked = lab.asked();
    assert_eq!(
        asked[..2],
        [format!("{} check", sha(1)), format!("{} optimize", sha(1))]
    );
    // No request of a rollback names a version, so it can never bring the old one back.
    for command in plan.commands() {
        assert!(
            !command.script.contains("8.6") && !command.script.contains("8.5"),
            "{}",
            command.script
        );
    }
}
