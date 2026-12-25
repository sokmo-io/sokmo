//! What is Laravel's own in a PHP site. The units, the socket, the pool, the sandbox and the way
//! folders are closed to the web server hold for any PHP app, and take these values from here.

use std::time::Duration;

use crate::php::PhpVersion;

/// The folder visitors see, inside a release.
pub const PUBLIC: &str = "public";

/// The only PHP file that runs for a visitor, inside [`PUBLIC`].
pub const ENTRY: &str = "index.php";

/// A worker starts again after an hour, which gives back memory a job leaked.
pub const WORKER_ARGS: &str = " --max-time=3600";

/// Folders below `shared` that a release expects, parents first.
pub const FOLDERS: &[&str] = &[
    "storage",
    "storage/app",
    "storage/app/public",
    "storage/app/private",
    "storage/framework",
    "storage/framework/cache",
    "storage/framework/cache/data",
    "storage/framework/sessions",
    "storage/framework/views",
    "storage/logs",
];

/// The one of [`FOLDERS`] whose files visitors may see, through the `public/storage` link.
pub const UPLOADS: &str = "storage/app/public";

/// Where `migrate` looks for a cached configuration, in the release's folder. A deploy makes sure that there
/// is none, so the migrations read `.env`. The live release needs this: its real cache serves visitors.
pub const MIGRATE_CONFIG: &str = "bootstrap/cache/config.migrate.php";

/// What a deploy runs inside a release. The agent accepts nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseTask {
    /// Whether this server has the PHP version and the extensions the release needs.
    Check,
    /// Run the migrations.
    Migrate,
    /// Cache the configuration, routes, events and views.
    Optimize,
    /// Make `public/storage`, and other links the app configures.
    Link,
    /// Tell a running `schedule:run` to stop.
    Interrupt,
}

impl ReleaseTask {
    /// Every task.
    pub const ALL: [Self; 5] = [Self::Check, Self::Migrate, Self::Optimize, Self::Link, Self::Interrupt];

    /// The task's name in a request to the agent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Migrate => "migrate",
            Self::Optimize => "optimize",
            Self::Link => "link",
            Self::Interrupt => "interrupt",
        }
    }

    /// Reads [`Self::as_str`].
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|task| task.as_str() == name)
    }

    /// How long the agent lets the task run.
    pub fn limit(self) -> Duration {
        Duration::from_secs(if self == Self::Migrate { 900 } else { 300 })
    }

    /// What PHP runs, in the release's own folder.
    pub fn args(self) -> Vec<&'static str> {
        match self {
            // With errors displayed, Composer's check does not print its message a second time.
            Self::Check => vec![
                "-d",
                "display_errors=stderr",
                "-r",
                code(include_str!("laravel_php/check.php")),
            ],
            Self::Optimize => vec![
                "-d",
                "display_errors=stderr",
                "-r",
                code(include_str!("laravel_php/optimize.php")),
            ],
            _ => {
                let mut args = vec!["artisan"];
                args.extend(self.artisan());
                args.push("--no-interaction");
                args
            }
        }
    }

    fn artisan(self) -> &'static [&'static str] {
        match self {
            Self::Check => &[],
            Self::Migrate => &["migrate", "--force"],
            Self::Optimize => &["optimize"],
            Self::Link => &["storage:link", "--force"],
            Self::Interrupt => &["schedule:interrupt"],
        }
    }

    /// What people see, such as `php8.5 artisan optimize`.
    pub fn display(self, version: PhpVersion) -> String {
        match self {
            Self::Check => format!("check PHP {version} and its extensions"),
            _ => format!("php{version} artisan {}", self.artisan().join(" ")),
        }
    }
}

fn code(file: &'static str) -> &'static str {
    file.trim_start_matches("<?php")
}

/// How many names [`missing`] gives at most.
pub const MAX_MISSING: usize = 20;

/// What [`ReleaseTask::Check`] said about extensions the server lacks. The release can print what it
/// likes, so only short names pass.
pub fn missing(errors: &str) -> Vec<String> {
    let last = errors.trim_end().lines().last().unwrap_or_default();
    let Some((_, names)) = last.rsplit_once(" on this server does not have: ") else {
        return Vec::new();
    };
    let plain = |name: &&str| {
        (1..=32).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    };
    names
        .trim_end_matches('.')
        .split(", ")
        .filter(plain)
        .take(MAX_MISSING)
        .map(String::from)
        .collect()
}

/// Whether Composer's own check, as a part of [`ReleaseTask::Check`], wants a newer PHP.
pub fn needs_newer(errors: &str) -> bool {
    errors.contains("Your Composer dependencies require a PHP version")
}

/// Compiled views, inside a release. In the shared `storage`, `view:cache` of a new release would
/// first delete the views of the one that serves.
pub const VIEWS: &str = "bootstrap/cache/views";

/// Runs the app's own commands, such as `queue:work`.
pub fn command(version: PhpVersion, base_dir: &str) -> String {
    format!("/usr/bin/php{version} {base_dir}/current/artisan")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_see_the_artisan_command_and_not_the_script_around_it() {
        for (task, seen) in [
            (ReleaseTask::Optimize, "php8.5 artisan optimize"),
            (ReleaseTask::Interrupt, "php8.5 artisan schedule:interrupt"),
        ] {
            assert_eq!(task.display(PhpVersion::V8_5), seen);
        }
        let args = ReleaseTask::Optimize.args();
        // Without a file, `php -r` takes no opening tag.
        assert!(!args[3].contains("<?php"));
        for file in ["APP_CONFIG_CACHE", "APP_ROUTES_CACHE", "APP_EVENTS_CACHE"] {
            assert!(args[3].contains(file), "{file} would be missing while it is made again");
        }
    }

    #[test]
    fn a_release_cannot_say_more_than_short_names() {
        let says = |names: &str| {
            missing(&format!(
                "Deprecated: x\nThis release needs PHP extensions that PHP 8.5.14 on this server does not have: {names}.\n"
            ))
        };
        assert_eq!(says("gmp, zend-opcache"), ["gmp", "zend-opcache"]);
        assert_eq!(says("gmp, <b>planted</b>, https://planted.example, "), ["gmp"]);
        assert!(says(&"a".repeat(33)).is_empty());
        assert_eq!(says(&vec!["x"; 100].join(", ")).len(), MAX_MISSING);
        for other in ["", "Killed", "This release needs nothing."] {
            assert!(missing(other).is_empty());
        }
    }
}
