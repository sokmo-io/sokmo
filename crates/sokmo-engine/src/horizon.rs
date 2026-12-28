//! Laravel Horizon in place of a site's usual queue workers.
//!
//! It runs in the unit of the site's first worker. So there is never one beside the other, and a deploy, an update, a
//! new environment and the end of the server treat it like any worker. Horizon itself starts as many processes as the
//! app's `config/horizon.php` says, for the queues that stand there.

use serde::{Deserialize, Serialize};

use crate::{SiteTarget, laravel_php};

/// A release has Horizon when it has this folder.
pub const PACKAGE: &str = "vendor/laravel/horizon";

/// `nice` in `config/horizon.php` makes its processes wait for others. Without this, Horizon would end with an error.
/// More than others is still not possible.
const LIMITS: &str = "SystemCallFilter=setpriority\n";

/// What a unit for background work runs.
pub(crate) struct Commands {
    /// The app's own program, before its command.
    pub app: String,
    /// What follows `queue:work`.
    pub queue_args: String,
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
        let (worker, limits) = if site.workers.horizon {
            (horizon_or(&app, &usual), LIMITS)
        } else {
            (usual, "")
        };
        Self {
            app,
            queue_args,
            worker,
            limits,
        }
    }
}

/// systemd starts it in the folder of the live release, so each start sees what that one has. An older release from
/// before Horizon gets the usual worker, and its jobs do not wait. `exec` leaves no shell behind that a signal would
/// have to pass.
fn horizon_or(app: &str, usual: &str) -> String {
    format!(
        "/bin/sh -c 'if [ -d {PACKAGE} ]; then exec {app} horizon; fi; \
         echo \"This release has no Horizon. The usual worker runs in its place.\"; exec {usual}'"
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
        let app = "/usr/bin/php8.5 /home/shop/shop/current/artisan";
        let usual = format!("{app} queue:work --queue=high,default --max-time=3600");
        assert_eq!(Commands::of(&without).worker, usual);
        assert_eq!(Commands::of(&without).limits, "");
        let both = Commands::of(&with).worker;
        // Which one is asked at every start, and only one of them can run.
        assert!(both.starts_with(&format!(
            "/bin/sh -c 'if [ -d {PACKAGE} ]; then exec {app} horizon; fi; "
        )));
        assert!(both.ends_with(&format!("; exec {usual}'")));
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

    /// The line of the unit, run by a shell in a release with Horizon and in one without it.
    #[test]
    fn a_release_without_horizon_gets_the_usual_worker() {
        let folder = std::env::temp_dir().join(format!("sokmo-engine-horizon-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("new").join(PACKAGE)).unwrap();
        std::fs::create_dir_all(folder.join("old/vendor/laravel")).unwrap();
        let line = horizon_or("echo", "echo queue:work --queue=a,b");
        let script = line.strip_prefix("/bin/sh -c '").unwrap().strip_suffix('\'').unwrap();
        let run = |release: &str| {
            let mut shell = std::process::Command::new("/bin/sh");
            let out = shell
                .args(["-c", script])
                .current_dir(folder.join(release))
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(run("new"), "horizon\n");
        assert!(run("old").ends_with("\nqueue:work --queue=a,b\n"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
