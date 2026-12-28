//! Building a PHP site on its own server.
//!
//! A build is a job like those in [`crate::job`], with commands of its own: `sokmo-agent build …`. So a
//! long backup never holds up a deploy. A server runs one build at a time.
//!
//! The agent gets the code of one commit, installs the packages, runs the app's own scripts and packs a
//! release, the same steps in the same order as `ops/github-actions/deploy-php.yml`. The deploy then takes
//! that release from the server ([`crate::DeployOptions::built_here`]) instead of from GitHub.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::HELPER;
use crate::job::{JobProblem, JobStep, START_LIMIT, job_id_time};
use crate::{RemoteCommand, ValidationError};

pub mod frontend;
pub mod packages;

pub use frontend::{Frontend, NODE_AGENT, PackageManager};
pub use packages::{PACKAGES_AGENT, Packages};

/// The first sokmo-agent that builds. An older one answers "Unknown operation".
pub const BUILD_AGENT: (u64, u64, u64) = (0, 17, 0);

/// What a build does after the packages are there, when nobody chose another command. It runs the
/// scripts of `composer.json`, which the download leaves out.
pub const INSTALL: &str = "composer install --no-dev --no-interaction --no-progress --optimize-autoloader";

/// The longest command that somebody can write, in bytes.
pub const MAX_COMMAND: usize = 4096;

/// The longest sign-in for private packages, in bytes.
pub const MAX_SIGN_IN: usize = 16 * 1024;

/// Memory that a build may use when nobody chose another number, in MiB.
pub const MEMORY: u32 = 600;

/// The least memory a build of a small Laravel app works with, in MiB.
pub const LEAST_MEMORY: u32 = 256;

/// The most one site keeps of the packages it downloaded, in MiB.
pub const KEPT_PACKAGES: u32 = 500;

/// The most bytes that one answer to [`log`] holds.
pub const LOG_PART: usize = 64 * 1024;

/// The code to build, and how.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildWork {
    /// The registered site. Its PHP version and extensions are those of the build.
    pub site: u64,
    /// The site's ownership mark, as in [`crate::agent::SiteSpec::owner`].
    pub owner: String,
    /// The signed address of the code. It ends after a few minutes.
    pub code: String,
    /// What Composer signs in with, as in its variable `COMPOSER_AUTH`. Only the download of the packages gets
    /// it, and that runs no script and no plugin of anybody.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<String>,
    /// The command after the download of the packages. Absent, it is [`INSTALL`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    /// The most memory that one of the last good builds of the site used, in MiB. With less than this,
    /// the build does not begin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_mib: Option<u32>,
    /// The frontend, when the app has one. Only an agent from [`NODE_AGENT`] on takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frontend: Option<Frontend>,
    /// Uses nothing that earlier builds of the site kept, and removes it. Only an agent from
    /// [`PACKAGES_AGENT`] on takes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
}

impl BuildWork {
    pub(crate) fn valid(&self) -> bool {
        self.site > 0
            && crate::database::valid_owner(&self.owner)
            && is_code_address(&self.code)
            && self.sign_in.as_deref().is_none_or(is_sign_in)
            && self.install.as_deref().is_none_or(is_command)
            && self.frontend.as_ref().is_none_or(Frontend::valid)
    }
}

/// Whether code can come from `url`. It goes to curl in a line of its settings, where a quote or a line break
/// would add one. The address of a public repository has no signature.
pub fn is_code_address(url: &str) -> bool {
    url.starts_with("https://")
        && url.len() <= 4096
        && url.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
}

/// Whether `text` can be a build command: it is not empty, not too long, and has no control characters but
/// new lines and tabs.
pub fn is_command(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= MAX_COMMAND
        && text
            .chars()
            .all(|char| !char.is_control() || matches!(char, '\n' | '\t'))
}

/// Whether `text` is what Composer reads from `COMPOSER_AUTH`: an object of objects or lists, in one line.
pub fn is_sign_in(text: &str) -> bool {
    text.len() <= MAX_SIGN_IN
        && !text.contains(['\n', '\r', '\0'])
        && serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text)
            .is_ok_and(|kinds| !kinds.is_empty() && kinds.values().all(|kind| kind.is_object() || kind.is_array()))
}

/// The words of a sign-in that nobody may read: every text in it but the names of users.
pub fn secrets(sign_in: &str) -> Vec<String> {
    fn collect(value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) => found.push(text.clone()),
            serde_json::Value::Array(values) => values.iter().for_each(|value| collect(value, found)),
            serde_json::Value::Object(fields) => fields
                .iter()
                .filter(|(name, _)| *name != "username")
                .for_each(|(_, value)| collect(value, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    if let Ok(value) = serde_json::from_str(sign_in) {
        collect(&value, &mut found);
    }
    // A short word such as "x" would only make holes in the log.
    found.retain(|text| text.len() >= 6);
    // A long one can hold a short one.
    found.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    found.dedup();
    found
}

/// The versions of Composer that the agent has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerVersions {
    /// The one that builds.
    pub now: String,
    /// The one from before, to go back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// Somebody chose `now`, so no newer one takes its place. Otherwise builds keep it up to date.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,
}

/// Whether `text` is a version of Composer, such as `2.11.4`. It is part of an address and a path.
pub fn is_composer_version(text: &str) -> bool {
    let parts: Vec<_> = text.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| (1..=3).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
}

/// The newest Composer 2 of these. The next major version can need other commands, so it never counts.
pub fn newest_composer<'a>(versions: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let number = |version: &str| -> Vec<u32> { version.split('.').filter_map(|part| part.parse().ok()).collect() };
    versions
        .into_iter()
        .filter(|version| is_composer_version(version) && version.starts_with("2."))
        .max_by_key(|version| number(version))
}

/// What the agent knows about a build, in [`crate::job::JobStatus::build`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildReport {
    /// The PHP that built, such as `8.5.14`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php: Option<String>,
    /// The Composer that built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer: Option<String>,
    /// The Node.js that built the frontend, such as `24.11.1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// The lock file that the JavaScript packages were installed by, such as `package-lock.json`. Empty: the app
    /// has none. Absent: no frontend, an own install command, or the build ended before it looked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_file: Option<String>,
    /// Where the packages of PHP came from. Absent: the agent is older, or the build ended before it looked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub php_packages: Option<Packages>,
    /// The same for the JavaScript packages. Absent also without a frontend.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontend_packages: Option<Packages>,
    /// The steps that ended, in their order.
    pub steps: Vec<StepTime>,
    /// The most memory it used at once, in MiB. It is looked at a few times in a second.
    pub peak_mib: u32,
    /// With [`crate::job::JobProblem::ServerMemory`]: what the server could give, in MiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_mib: Option<u32>,
    /// With [`crate::job::JobProblem::ServerMemory`]: what the build needs, in MiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needed_mib: Option<u32>,
    /// The release, once it is packed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<BuiltRelease>,
}

impl BuildReport {
    /// Whether the build ran `npm install`, or its like, because the app has no lock file. The next build can then
    /// get other versions of the packages.
    pub fn has_no_lock_file(&self) -> bool {
        self.lock_file.as_deref() == Some("")
    }

    /// What to tell a person about a build with this report that ended with this problem.
    pub fn message(&self, problem: JobProblem) -> &'static str {
        match problem {
            JobProblem::FrontendLockMismatch => frontend::lock_message(self.lock_file.as_deref()),
            other => other.message_for_build(),
        }
    }
}

/// How long one step took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepTime {
    /// The step.
    pub step: JobStep,
    /// Milliseconds.
    pub ms: u64,
}

/// The packed release that waits on the server for its deploy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltRelease {
    /// Its SHA-256, for [`crate::Release::artifact_sha256`].
    pub sha256: String,
    /// Its size.
    pub bytes: u64,
}

/// A part of what a build printed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPart {
    /// Where to go on the next time.
    pub next: u64,
    /// Whether there is more to read now.
    pub more: bool,
    /// The lines, without control characters and secrets.
    pub lines: Vec<LogLine>,
}

/// One line of a build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLine {
    /// The step that printed it.
    pub step: JobStep,
    /// What it said.
    pub text: String,
}

impl LogPart {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Option<Self> {
        serde_json::from_str(output.trim()).ok()
    }
}

/// Reads a build's status. The answer is a [`crate::job::JobAnswer`].
pub fn status(id: &str) -> Result<RemoteCommand, ValidationError> {
    about(id, "status", "", 30)
}

/// Stops a build and waits until it ended and its files are gone. The answer is a [`crate::job::JobAnswer`].
pub fn stop(id: &str) -> Result<RemoteCommand, ValidationError> {
    about(id, "stop", "", 90)
}

/// Reads what a build printed, from a position on. The answer is a [`LogPart`].
pub fn log(id: &str, from: u64) -> Result<RemoteCommand, ValidationError> {
    about(id, "log", &format!(" {from}"), 30)
}

/// Removes the packed release of a build that no deploy takes. Removing it twice is no mistake.
pub fn discard(id: &str) -> Result<RemoteCommand, ValidationError> {
    about(id, "drop", "", 30)
}

fn about(id: &str, verb: &str, more: &str, seconds: u64) -> Result<RemoteCommand, ValidationError> {
    job_id_time(id).ok_or(ValidationError::Job)?;
    Ok(RemoteCommand {
        key: format!("build.{verb}"),
        script: format!("{HELPER} build {verb} {id}{more}"),
        display: format!("Build {verb}"),
        stdin: None,
        timeout: Duration::from_secs(seconds),
    })
}

// JSON writes some characters with six bytes.
const _: () = assert!(6 * (3 * MAX_COMMAND + MAX_SIGN_IN + frontend::MAX_VALUES_SIZE) + 8192 < START_LIMIT);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{JobLimits, JobRequest, JobWork, start};

    const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";

    fn work() -> BuildWork {
        BuildWork {
            site: 7,
            owner: "owner-1".into(),
            code: "https://codeload.example.com/acme/shop/legacy.tar.gz/4f2a9c1e?token=planted".into(),
            sign_in: None,
            install: None,
            used_mib: None,
            frontend: None,
            fresh: false,
        }
    }

    fn request(work: BuildWork) -> JobRequest {
        JobRequest {
            id: ID.into(),
            work: JobWork::Build(work),
            limits: JobLimits::BUILD,
        }
    }

    #[test]
    fn a_build_has_commands_of_its_own_and_its_secrets_travel_on_stdin() {
        let command = start(&request(BuildWork {
            sign_in: Some(r#"{"github-oauth":{"github.com":"planted-token"}}"#.into()),
            ..work()
        }))
        .unwrap();
        assert_eq!(command.script, format!("{HELPER} build start"));
        assert!(!format!("{} {}", command.display, command.script).contains("planted"));
        let sent = String::from_utf8(command.stdin.unwrap()).unwrap();
        assert!(sent.contains(r#""kind":"build","site":7"#), "{sent}");
        assert_eq!(status(ID).unwrap().script, format!("{HELPER} build status {ID}"));
        assert_eq!(log(ID, 12).unwrap().script, format!("{HELPER} build log {ID} 12"));
        assert!(log("1; id", 0).is_err() && stop("").is_err());
    }

    #[test]
    fn a_build_that_uses_nothing_kept_says_so_and_every_other_request_stays_the_same() {
        let sent = |fresh| serde_json::to_string(&BuildWork { fresh, ..work() }).unwrap();
        assert!(sent(true).ends_with(r#","fresh":true}"#), "{}", sent(true));
        assert!(!sent(false).contains("fresh"), "{}", sent(false));
        assert!(!serde_json::from_str::<BuildWork>(&sent(false)).unwrap().fresh);
    }

    #[test]
    fn a_build_that_could_add_a_line_to_a_program_is_refused() {
        let refused = |edit: fn(&mut BuildWork)| {
            let mut work = work();
            edit(&mut work);
            start(&request(work)).is_err()
        };
        assert!(!refused(|_| {}));
        assert!(!refused(
            |work| work.install = Some("composer install\nphp artisan inspire".into())
        ));
        assert!(refused(|work| work.site = 0));
        assert!(refused(|work| work.owner = "'".into()));
        assert!(refused(
            |work| work.code = "https://example.com/a?b=\"\noutput = /etc/passwd".into()
        ));
        assert!(refused(|work| work.code = "file:///etc/passwd?".into()));
        assert!(refused(|work| work.install = Some(" \n".into())));
        assert!(refused(|work| work.install = Some("composer\0install".into())));
        assert!(refused(|work| work.install = Some("a".repeat(MAX_COMMAND + 1))));
        for sign_in in [
            "",
            "planted",
            "[]",
            "{}",
            r#"{"http-basic":"planted"}"#,
            "{\"http-basic\":\n{}}",
        ] {
            assert!(!is_sign_in(sign_in), "{sign_in}");
        }
    }

    #[test]
    fn every_secret_of_a_sign_in_is_known_and_the_longest_comes_first() {
        let sign_in = r#"{"http-basic":{"repo.example.com":{"username":"ada@example.com","password":"planted-1"}},
            "github-oauth":{"github.com":"planted-1-and-more"},"gitlab-token":{"gitlab.example.com":
            {"username":"ada","token":"planted-3"}},"bearer":{"example.com":"x"}}"#;
        assert_eq!(secrets(sign_in), ["planted-1-and-more", "planted-1", "planted-3"]);
    }

    #[test]
    fn a_change_of_composer_names_the_version() {
        let set = |version: Option<&str>, newest: Option<&str>| JobRequest {
            work: JobWork::SetComposer {
                version: version.map(Into::into),
                newest: newest.map(Into::into),
            },
            limits: JobLimits::COMPOSER,
            ..request(work())
        };
        let good = Some("2.10.1");
        for (version, newest, sent) in [
            (None, None, r#"{"kind":"set_composer"}"#),
            (good, None, r#"{"kind":"set_composer","version":"2.10.1"}"#),
            (None, good, r#"{"kind":"set_composer","newest":"2.10.1"}"#),
        ] {
            assert!(start(&set(version, newest)).is_ok(), "{sent}");
            assert_eq!(serde_json::to_string(&set(version, newest).work).unwrap(), sent);
        }
        for bad in ["1.10.27", "3.0.0", "before", "2.10", ""] {
            assert!(start(&set(Some(bad), None)).is_err(), "{bad}");
            assert!(start(&set(None, Some(bad))).is_err(), "{bad}");
        }
        // It cannot stay with one and follow the newest.
        assert!(start(&set(good, good)).is_err());
    }

    #[test]
    fn a_version_of_composer_is_three_numbers() {
        assert!(is_composer_version("2.11.4"));
        for bad in ["", "2.11", "2.11.4-RC1", "../2.11.4", "2.11.", "2.11.4.1", "2.11.4444"] {
            assert!(!is_composer_version(bad), "{bad}");
        }
    }

    #[test]
    fn the_newest_composer_is_the_highest_stable_2() {
        for (versions, newest) in [
            (&["2.2.34", "2.11.4", "2.9.10"][..], Some("2.11.4")),
            (&["3.0.0", "2.11.4", "1.10.28"], Some("2.11.4")),
            (&["2.12.0-RC1", "2.11.4", "20.1.0"], Some("2.11.4")),
            (&["2.11.4", "2.11.10"], Some("2.11.10")),
            (&["3.0.0", "../2.1.1"], None),
            (&[], None),
        ] {
            assert_eq!(newest_composer(versions.iter().copied()), newest, "{versions:?}");
        }
    }

    #[test]
    fn who_decides_about_composer_is_only_said_when_a_person_did() {
        let read = |text: &str| serde_json::from_str::<ComposerVersions>(text).unwrap();
        let by_itself = read(r#"{"now":"2.11.4"}"#);
        assert!(!by_itself.chosen);
        assert_eq!(serde_json::to_string(&by_itself).unwrap(), r#"{"now":"2.11.4"}"#);
        assert!(read(r#"{"now":"2.11.4","chosen":true}"#).chosen);
    }
}
