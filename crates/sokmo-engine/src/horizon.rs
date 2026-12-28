//! Laravel Horizon in place of a site's usual queue workers.
//!
//! It runs in the unit of the site's first worker. So there is never one beside the other, and a deploy, an update, a
//! new environment and the end of the server treat it like any worker. Horizon itself starts as many processes as the
//! app's `config/horizon.php` says, for the queues that stand there.

use serde::{Deserialize, Serialize};

use crate::php::PhpVersion;
use crate::{SiteTarget, laravel_php};

/// A release has Horizon when it has this folder.
pub const PACKAGE: &str = "vendor/laravel/horizon";

/// `nice` in `config/horizon.php` makes its processes wait for others. Without this, Horizon would end with an error.
/// More than others is still not possible.
const LIMITS: &str = "SystemCallFilter=setpriority\n";

/// All instances have one file, so after a power cut in the middle of a change the other workers could start as well.
/// systemd skips them, which is no failure.
const ONLY_THE_FIRST: &str = "ExecCondition=/usr/bin/test %i = 1\n";

/// What a unit for background work runs.
pub(crate) struct Commands {
    /// The app's own program, before its command.
    pub app: String,
    /// What follows `queue:work`.
    pub queue_args: String,
    /// A line that lets only some instances of that unit start.
    pub condition: &'static str,
    /// What the unit of a worker starts.
    pub worker: String,
    /// More lines for the sandbox of that unit.
    pub limits: &'static str,
}

impl Commands {
    pub fn of(site: &SiteTarget) -> Self {
        let mut queue_args = site.workers.queue_args();
        let app = match site.php {
            Some(version) => {
                queue_args.push_str(laravel_php::WORKER_ARGS);
                laravel_php::command(version, &site.base_dir)
            }
            None => format!("{}/current/{}", site.base_dir, site.binary_name),
        };
        let usual = format!("{app} queue:work{queue_args}");
        let (condition, worker, limits) = match site.php.filter(|_| site.workers.horizon) {
            Some(version) => (ONLY_THE_FIRST, horizon_or(version, &queue_args), LIMITS),
            None => ("", usual, ""),
        };
        Self {
            condition,
            app,
            queue_args,
            worker,
            limits,
        }
    }
}

/// systemd starts it in the folder of the live release, so each start sees what that one has. An older release from
/// before Horizon gets the usual worker, and its jobs do not wait. `exec` leaves no shell behind that a signal would
/// have to pass. `./artisan` is in that same folder, also when `current` leads to another release meanwhile.
fn horizon_or(version: PhpVersion, queue_args: &str) -> String {
    let app = format!("/usr/bin/php{version} ./artisan");
    format!(
        "/bin/sh -c 'if [ -d {PACKAGE} ]; then exec {app} horizon; fi; \
         echo \"This release has no Horizon. The usual worker runs in its place.\"; exec {app} queue:work{queue_args}'"
    )
}

/// How the Horizon of a site is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HorizonStatus {
    /// What runs in the place of the workers.
    pub runs: Runs,
    /// How many processes work on jobs. 0 for longer while Horizon runs: `config/horizon.php` has nothing for the
    /// `APP_ENV` of the site, and every job waits.
    #[serde(default)]
    pub processes: u32,
    /// The queues that they look at.
    #[serde(default)]
    pub queues: Vec<String>,
}

/// What runs in the place of the workers of a site with Horizon.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runs {
    /// Horizon.
    Horizon,
    /// The live release has no Horizon, so the usual worker looks at the queues of the site.
    UsualWorker,
    /// Neither, such as before the first release or while it starts.
    #[default]
    Nothing,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::agent::SiteSpec;

    fn site(horizon: bool) -> SiteTarget {
        let spec = r#"{"id":1,"user":"shop","database":"shop","owner":"owner-1","slug":"shop","domain":"example.com",
            "aliases":[],"www_redirect":false,"port":8001,"binary_name":"shop","workers":3,"queues":["high","default"],
            "runtime":"php","php":"8.5"}"#;
        let mut site = serde_json::from_str::<SiteSpec>(spec).unwrap().target().unwrap();
        site.workers.horizon = horizon;
        site
    }

    #[test]
    fn horizon_takes_the_place_of_all_workers() {
        let (with, without) = (site(true), site(false));
        assert_eq!(with.worker_units(), without.worker_units()[..1]);
        let usual = "queue:work --queue=high,default --max-time=3600";
        assert_eq!(
            Commands::of(&without).worker,
            format!("/usr/bin/php8.5 /home/shop/shop/current/artisan {usual}")
        );
        assert_eq!(Commands::of(&without).limits, "");
        let both = Commands::of(&with).worker;
        // Which one is asked at every start, and only one of them can run.
        let app = "/usr/bin/php8.5 ./artisan";
        assert!(both.starts_with(&format!(
            "/bin/sh -c 'if [ -d {PACKAGE} ]; then exec {app} horizon; fi; "
        )));
        assert!(both.ends_with(&format!("; exec {app} {usual}'")));
    }

    #[test]
    fn only_php_has_horizon() {
        assert!(site(true).validate().is_ok());
        let rust = SiteTarget {
            runtime: Runtime::Rust,
            php: None,
            ..site(true)
        };
        assert_eq!(rust.validate(), Err(crate::ValidationError::Horizon));
    }

    /// Every instance has the same file. After a power cut in the middle of a change, others than the first can still
    /// start by themselves.
    #[test]
    fn only_the_first_instance_starts() {
        let condition = Commands::of(&site(true)).condition;
        let test = condition.strip_prefix("ExecCondition=").unwrap().trim_end();
        for (instance, starts) in [("1", true), ("2", false), ("8", false), ("11", false)] {
            let line = test.replace("%i", instance);
            let mut words = line.split(' ');
            // On a Mac it is in another folder.
            assert_eq!(words.next(), Some("/usr/bin/test"));
            let done = std::process::Command::new("test").args(words).status().unwrap();
            assert_eq!(done.code(), Some(i32::from(!starts)), "{line}");
        }
        assert_eq!(Commands::of(&site(false)).condition, "");
    }

    /// systemd chose the folder of a release, and `current` leads to another one since.
    #[test]
    fn the_release_that_was_looked_at_is_the_one_that_runs() {
        use std::os::unix::fs::PermissionsExt;
        let base = &std::env::temp_dir().join(format!("sokmo-engine-horizon-race-{}", std::process::id()));
        for release in ["new", "old"] {
            std::fs::create_dir_all(base.join(release)).unwrap();
            std::fs::write(base.join(release).join("artisan"), release).unwrap();
        }
        std::fs::create_dir_all(base.join("new").join(PACKAGE)).unwrap();
        let php = base.join("php");
        std::fs::write(&php, "#!/bin/sh\ncat \"$1\"\nshift\necho \" $*\"\n").unwrap();
        std::fs::set_permissions(&php, std::fs::Permissions::from_mode(0o755)).unwrap();
        let line = Commands::of(&site(true)).worker;
        let line = line.replace("/home/shop/shop", base.to_str().unwrap());
        let line = line.replace("/usr/bin/php8.5", php.to_str().unwrap());
        let script = line.strip_prefix("/bin/sh -c '").unwrap().strip_suffix('\'').unwrap();
        for (looked_at, live, runs) in [
            ("new", "old", "new horizon"),
            ("old", "new", "old queue:work --queue=high,default --max-time=3600"),
        ] {
            let _ = std::fs::remove_file(base.join("current"));
            std::os::unix::fs::symlink(live, base.join("current")).unwrap();
            let mut shell = std::process::Command::new("/bin/sh");
            let out = shell
                .args(["-c", script])
                .current_dir(base.join(looked_at))
                .output()
                .unwrap();
            let said = String::from_utf8(out.stdout).unwrap();
            assert_eq!(said.lines().last(), Some(runs));
        }
        std::fs::remove_dir_all(base).unwrap();
    }
}
