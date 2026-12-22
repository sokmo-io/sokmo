//! Work that keeps running on a server when the panel or the SSH connection goes away.
//!
//! The panel sends one [`JobRequest`]. The agent runs it as a temporary systemd unit and keeps a
//! small [`JobStatus`] file, which the panel reads whenever it is back. The same ID never runs twice.
//!
//! A status holds only numbers, times and fixed words. Nothing from the request's secrets, the
//! work's data or another program's error text fits in it. The one exception is the names of missing
//! PHP extensions, which are few, short and checked.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::{DatabaseIdentity, HELPER};
use crate::php::PhpVersion;
use crate::target::validate_health_path;
use crate::{RemoteCommand, ValidationError};

/// The first sokmo-agent that runs jobs. An older one answers "Unknown operation".
pub const JOB_AGENT: (u64, u64, u64) = (0, 11, 0);

/// The first sokmo-agent that knows [`JobWork::BackUp`].
pub const BACKUP_AGENT: (u64, u64, u64) = (0, 12, 0);

/// The first sokmo-agent that knows [`JobWork::ChangePhp`]. An older one answers "Invalid job request".
pub const CHANGE_PHP_AGENT: (u64, u64, u64) = (0, 14, 0);

/// The most parts one upload can have, by the rules of S3.
pub const MAX_PARTS: usize = 10_000;

/// How long the request of `job start` may be. A signature takes 67 bytes.
pub const START_LIMIT: usize = 1024 * 1024;

/// How old an ID may be when its job starts. It is far shorter than the time a status file is
/// kept, so an ID whose file is gone can never run again.
pub const JOB_ID_VALID: Duration = Duration::from_secs(24 * 60 * 60);

/// One piece of work for a server.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRequest {
    /// A version 7 UUID the panel makes once per job.
    pub id: String,
    /// What to do.
    pub work: JobWork,
    /// When systemd stops it.
    pub limits: JobLimits,
}

/// What a job does, with its settings.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum JobWork {
    /// Dump a site's database, keep nothing, and report how long it took and how big it was.
    MeasureDump {
        /// The site's database on this server.
        database: DatabaseIdentity,
    },
    /// Dump a site's database, encrypt it and send it to storage in parts. The panel finishes the
    /// upload, so a job that is cut off never leaves a file that looks like a backup.
    BackUp {
        /// The site's database on this server.
        database: DatabaseIdentity,
        /// Where the backup goes, and who can open it.
        upload: Upload,
    },
    /// Install a PHP version, or repair it. Does nothing when it is complete.
    InstallPhp {
        /// The version to have afterwards.
        version: PhpVersion,
    },
    /// Remove a PHP version that nothing uses.
    RemovePhp {
        /// The version to remove.
        version: PhpVersion,
    },
    /// Move a live PHP site to another version, after a trial beside it. Installs the version when it
    /// is missing. If anything fails or the job is cut off, the site is put back on its old version.
    ChangePhp {
        /// The registered site.
        site: u64,
        /// The site's ownership mark, as in [`crate::agent::SiteSpec::owner`].
        owner: String,
        /// The version to have afterwards.
        version: PhpVersion,
        /// The page that must answer `200`, as in [`crate::SiteTarget::health_path`].
        health_path: String,
    },
}

/// An upload the panel opened. It lets the server write parts of this one object and nothing else.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    /// The age public key to encrypt for.
    pub recipient: String,
    /// The signed URL that all parts share, without the part number and the signature.
    pub url: String,
    /// The size of every part but the last.
    pub part_mib: u32,
    /// One signature per part, in order.
    pub signatures: Vec<String>,
}

impl Upload {
    /// Where to `PUT` a part, counted from 1. `None` when the panel signed fewer.
    pub fn part_url(&self, number: usize) -> Option<String> {
        let signature = self.signatures.get(number.checked_sub(1)?)?;
        Some(format!("{}&partNumber={number}&X-Amz-Signature={signature}", self.url))
    }

    /// The URL and signatures end up in curl's settings, where a quote or a line break would add one.
    fn valid(&self) -> bool {
        let recipient = self
            .recipient
            .strip_prefix("age1")
            .is_some_and(|key| key.len() == 58 && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        let url = (self.url.starts_with("https://") || self.url.starts_with("http://"))
            && self.url.len() <= 4096
            && self.url.contains('?')
            && self
                .url
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'));
        recipient
            && url
            && (5..=128).contains(&self.part_mib)
            && (1..=MAX_PARTS).contains(&self.signatures.len())
            && self.signatures.iter().all(|signature| {
                signature.len() == 64 && signature.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
    }
}

/// The kind of a job, without its settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// See [`JobWork::MeasureDump`].
    MeasureDump,
    /// See [`JobWork::BackUp`].
    BackUp,
    /// See [`JobWork::InstallPhp`].
    InstallPhp,
    /// See [`JobWork::RemovePhp`].
    RemovePhp,
    /// See [`JobWork::ChangePhp`].
    ChangePhp,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

impl JobKind {
    /// Whether it can run apt. Such a job needs the whole system, and a stop waits until dpkg is done.
    pub fn changes_packages(self) -> bool {
        matches!(self, Self::InstallPhp | Self::RemovePhp | Self::ChangePhp)
    }
}

impl JobWork {
    /// The kind to show and store.
    pub fn kind(&self) -> JobKind {
        match self {
            Self::MeasureDump { .. } => JobKind::MeasureDump,
            Self::BackUp { .. } => JobKind::BackUp,
            Self::InstallPhp { .. } => JobKind::InstallPhp,
            Self::RemovePhp { .. } => JobKind::RemovePhp,
            Self::ChangePhp { .. } => JobKind::ChangePhp,
        }
    }
}

/// Hard limits for the whole job, enforced by systemd and the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobLimits {
    /// How long it may run.
    pub seconds: u32,
    /// Memory for all its processes together. PostgreSQL's own processes are not part of the job.
    pub memory_mib: u32,
    /// The largest file it may write. Only a job that changes packages can write outside the
    /// agent's job folder.
    pub file_mib: u32,
}

impl JobLimits {
    /// For a dump that is streamed: it needs time, but no disk.
    pub const STREAMED_DUMP: Self = Self {
        seconds: 6 * 60 * 60,
        memory_mib: 512,
        file_mib: 1,
    };

    /// For apt, which can first wait 10 minutes for another program that uses it.
    pub const PACKAGES: Self = Self {
        seconds: 30 * 60,
        memory_mib: 1024,
        file_mib: 1024,
    };
}

impl JobRequest {
    /// Checks everything that becomes part of a path, a unit or a command.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let JobLimits {
            seconds,
            memory_mib,
            file_mib,
        } = self.limits;
        let identity = |database: &DatabaseIdentity| {
            crate::database::is_identifier(&database.name) && crate::database::valid_owner(&database.owner)
        };
        let work = match &self.work {
            JobWork::MeasureDump { database } => identity(database),
            JobWork::BackUp { database, upload } => identity(database) && upload.valid(),
            JobWork::InstallPhp { .. } | JobWork::RemovePhp { .. } => true,
            JobWork::ChangePhp {
                site,
                owner,
                health_path,
                version: _,
            } => *site > 0 && crate::database::valid_owner(owner) && validate_health_path(health_path).is_ok(),
        };
        // A limit that is reached while dpkg works leaves apt broken.
        let work = work
            && (!self.work.kind().changes_packages()
                || (seconds >= JobLimits::PACKAGES.seconds
                    && memory_mib >= JobLimits::PACKAGES.memory_mib
                    && file_mib >= JobLimits::PACKAGES.file_mib));
        let valid = job_id_time(&self.id).is_some()
            && (60..=24 * 60 * 60).contains(&seconds)
            && (64..=4096).contains(&memory_mib)
            && (1..=1024).contains(&file_mib)
            && work;
        if valid { Ok(()) } else { Err(ValidationError::Job) }
    }
}

/// When the version 7 UUID `id` was made, in milliseconds since 1970. `None` for anything else,
/// including other ways to write the same UUID: an ID is also a file and unit name.
pub fn job_id_time(id: &str) -> Option<u64> {
    let shape = id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'7',
            19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        });
    let time = format!("{}{}", id.get(..8)?, id.get(9..13)?);
    shape.then(|| u64::from_str_radix(&time, 16).ok()).flatten()
}

/// Where a job is. Only [`JobState::Running`] can still change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// It is starting or working.
    Running,
    /// It did everything it had to.
    Succeeded,
    /// See [`JobStatus::problem`].
    Failed,
    /// Someone asked it to stop.
    Stopped,
    /// A word from a newer agent. [`JobStatus::finished_at`] still tells whether it ended.
    #[serde(other)]
    Unknown,
}

/// The part of the work a job reached last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStep {
    /// Accepted; its unit is not working yet.
    Starting,
    /// Reading from `pg_dump`.
    Dumping,
    /// Adding packages, or waiting for another program that uses apt.
    Installing,
    /// Removing packages, or waiting for another program that uses apt.
    Removing,
    /// Checking the live release against another PHP version.
    Checking,
    /// Asking a second PHP-FPM, with the new version, for the health page.
    Trying,
    /// Moving the live site to the new version and checking its health.
    Changing,
    /// The site answers on the new version. Its workers finish their jobs and follow.
    RestartingWorkers,
    /// Putting the site back on its old version.
    Restoring,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

/// Why a job failed. A fixed list: error text from other programs can hold names and data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobProblem {
    /// systemd did not start the unit.
    NotStarted,
    /// `pg_dump` ended with an error.
    DumpFailed,
    /// Another session held a lock on a table for too long.
    TableLocked,
    /// The built-in key of the PHP packages is not the expected one. Nothing was changed.
    WrongKey,
    /// apt cannot read the source of the PHP packages.
    PackageSource,
    /// Another program used apt for too long.
    PackagesBusy,
    /// apt or dpkg ended with an error, or PHP does not start.
    PackagesFailed,
    /// Something uses the PHP version, so it stays as it is.
    PhpInUse,
    /// `php` in the server's terminal is this version, and there is another one to choose instead.
    PhpInTerminal,
    /// apt would remove other packages too, so nothing was removed.
    OtherPackages,
    /// A deploy or another command of the site is at work. Nothing was changed.
    SiteBusy,
    /// The site is not as it was when the job started. Nothing was changed.
    SiteChanged,
    /// The live site does not answer `200` on its health page, before any change.
    SiteUnhealthy,
    /// Composer's own check wants a newer PHP. Nothing was changed.
    NeedsNewerPhp,
    /// See [`JobStatus::missing`]. Nothing was changed.
    MissingExtensions,
    /// The check of the live release did not give an answer. Nothing was changed.
    CheckFailed,
    /// The new version did not start or answer `200` in the trial. The live site was not touched.
    TrialFailed,
    /// The live site did not work on the new version, and is back on the old one.
    PhpUndone,
    /// The live site did not work on the new version, and does not work on the old one now either.
    PhpNotRestored,
    /// Storage said no to a part, and will say it again.
    UploadRefused,
    /// Storage could not be reached or had an error, also after several tries.
    UploadFailed,
    /// The backup needs more parts than the panel signed.
    TooLarge,
    /// It reached [`JobLimits::seconds`].
    TimeLimit,
    /// It reached [`JobLimits::memory_mib`].
    MemoryLimit,
    /// It ended without a result, as when the server restarts.
    Interrupted,
    /// A word from a newer agent.
    #[serde(other)]
    Unknown,
}

impl JobProblem {
    /// What to tell a person.
    pub fn message(self) -> &'static str {
        match self {
            Self::NotStarted => "The server could not start the job.",
            Self::DumpFailed => "pg_dump stopped with an error. Check that PostgreSQL is running.",
            Self::TableLocked => "A table stayed locked by another session, such as a migration.",
            Self::WrongKey => "The signing key for the PHP packages is not the expected one. Nothing was changed.",
            Self::PackageSource => {
                "The server could not read packages.sury.org. Check its internet connection, and that no other \
                 source for PHP is set up."
            }
            Self::PackagesBusy => "Another program is installing packages on the server. Try again when it is done.",
            Self::PackagesFailed => {
                "apt stopped with an error. See /var/log/apt/term.log on the server, then try again."
            }
            Self::PhpInUse => "A service or a running process on the server uses this PHP version.",
            Self::PhpInTerminal => {
                "This PHP version is the one chosen for the terminal. Choose another one there first."
            }
            Self::OtherPackages => "Other packages on the server need this PHP version. Nothing was removed.",
            Self::SiteBusy => "A deploy or another command of this site is running. Try again when it is done.",
            Self::SiteChanged => "The site changed since this was asked. Nothing was done. Try again.",
            Self::SiteUnhealthy => {
                "The site does not answer on its health page now. Repair it first, then change its PHP version."
            }
            Self::NeedsNewerPhp => "The live release needs a newer PHP version than this one. Nothing was changed.",
            Self::MissingExtensions => {
                "The live release needs PHP extensions that this PHP version does not have on the server. Nothing \
                 was changed."
            }
            Self::CheckFailed => {
                "The server could not check the live release with this PHP version. Nothing was changed."
            }
            Self::TrialFailed => {
                "In a trial with the new PHP version, the health page did not answer 200. The live site was not \
                 touched."
            }
            Self::PhpUndone => "The site did not work on the new PHP version, so it is back on the old one.",
            Self::PhpNotRestored => {
                "The site did not work on the new PHP version, and going back to the old one did not work either. \
                 Check the site now."
            }
            Self::UploadRefused => "The storage service refused the upload. Test the storage connection.",
            Self::UploadFailed => "The server could not send the backup to storage, also after several tries.",
            Self::TooLarge => "The database grew too much during the backup. Try again.",
            Self::TimeLimit => "It took longer than its time limit.",
            Self::MemoryLimit => "It needed more memory than its limit.",
            Self::Interrupted => "It was cut off, for example by a server restart.",
            Self::Unknown => "It failed for a reason this version of Sokmo does not know. Update Sokmo to see it.",
        }
    }
}

impl std::fmt::Display for JobProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for JobProblem {}

/// What the agent keeps and reports about a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStatus {
    /// The ID from the request.
    pub id: String,
    /// What it does.
    pub kind: JobKind,
    /// Where it is.
    pub state: JobState,
    /// The part of the work it reached last.
    pub step: JobStep,
    /// Seconds since 1970, by the server's clock.
    pub started_at: u64,
    /// When this status was written.
    pub updated_at: u64,
    /// Set once the state is final.
    pub finished_at: Option<u64>,
    /// The size of the compressed dump so far. For a backup, what storage has accepted so far.
    pub bytes: u64,
    /// The major version of the PostgreSQL that made the dump. It restores into this one or newer.
    #[serde(default)]
    pub postgres: Option<u16>,
    /// Set when the job failed.
    pub problem: Option<JobProblem>,
    /// The PHP extensions the release needs and the server does not have, such as `gmp`. The app can
    /// choose these words, so there are at most [`crate::laravel_php::MAX_MISSING`] short names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// What the health page answered last when it was not `200`. `None` when there was no answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<u16>,
    /// After a change of PHP version: what still ran on the old one when the job ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_php: Option<OldPhp>,
}

/// How many processes of a site run on the PHP version it had before. None of them is wrong: they
/// finish what they do, and whatever starts next uses the new version.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OldPhp {
    /// Of the web server.
    pub web: u32,
    /// Queue workers.
    pub workers: u32,
    /// A run of the scheduler, and its tasks in the background.
    pub scheduler: u32,
    /// Others of the same Linux user, such as a command in an SSH session.
    pub other: u32,
}

impl OldPhp {
    /// All of them.
    pub fn total(self) -> u32 {
        self.web + self.workers + self.scheduler + self.other
    }
}

/// The agent's answer to every job command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum JobAnswer {
    /// The job with the ID that was asked for.
    Job(JobStatus),
    /// Nothing was started: a server runs one job at a time. The ID can be used again.
    Busy {
        /// The job that is running.
        running: String,
    },
    /// The server has no job with this ID.
    Unknown,
}

impl JobAnswer {
    /// Reads the agent's output.
    pub fn parse(output: &str) -> Option<Self> {
        serde_json::from_str(output.trim()).ok()
    }
}

/// Starts a job, or reports on it if this ID was started before. So after a lost connection it is
/// safe to send the same request again.
pub fn start(request: &JobRequest) -> Result<RemoteCommand, ValidationError> {
    request.validate()?;
    Ok(RemoteCommand {
        key: "job.start".into(),
        script: format!("{HELPER} job start"),
        display: "Start a job on the server".into(),
        stdin: Some(serde_json::to_vec(request).map_err(|_| ValidationError::Job)?),
        timeout: Duration::from_secs(60),
    })
}

/// Reads a job's status.
pub fn status(id: &str) -> Result<RemoteCommand, ValidationError> {
    about("status", id, 30)
}

/// Stops a job and waits until it ended. A job that already ended keeps its result, and one that
/// is changing packages finishes that first.
pub fn stop(id: &str) -> Result<RemoteCommand, ValidationError> {
    about("stop", id, 90)
}

fn about(verb: &str, id: &str, seconds: u64) -> Result<RemoteCommand, ValidationError> {
    job_id_time(id).ok_or(ValidationError::Job)?;
    Ok(RemoteCommand {
        key: format!("job.{verb}"),
        script: format!("{HELPER} job {verb} {id}"),
        display: format!("Job {verb}"),
        stdin: None,
        timeout: Duration::from_secs(seconds),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";

    fn database() -> DatabaseIdentity {
        DatabaseIdentity {
            name: "shop".into(),
            owner: "owner-1".into(),
        }
    }

    fn request() -> JobRequest {
        JobRequest {
            id: ID.into(),
            work: JobWork::MeasureDump { database: database() },
            limits: JobLimits::STREAMED_DUMP,
        }
    }

    #[test]
    fn words_from_a_newer_agent_do_not_hide_the_rest() {
        let answer = format!(
            r#"{{"answer":"job","id":"{ID}","kind":"move_site","state":"paused","step":"packing","started_at":1,
            "updated_at":2,"finished_at":3,"bytes":4,"problem":"moon_phase","mood":"good"}}"#
        );
        let Some(JobAnswer::Job(status)) = JobAnswer::parse(&answer) else {
            panic!("the answer was not readable");
        };
        assert_eq!(status.kind, JobKind::Unknown);
        assert_eq!(status.state, JobState::Unknown);
        assert_eq!(status.step, JobStep::Unknown);
        assert_eq!(status.problem, Some(JobProblem::Unknown));
        assert_eq!((status.finished_at, status.bytes), (Some(3), 4));
    }

    #[test]
    fn an_id_is_one_spelling_of_a_version_7_uuid() {
        assert_eq!(job_id_time(ID), Some(0x019b_4d3c_7a00));
        for bad in [
            "",
            "019b4d3c7a007c3e9b1a0123456789ab",
            "019B4D3C-7A00-7C3E-9B1A-0123456789AB",
            "019b4d3c-7a00-4c3e-9b1a-0123456789ab",
            "019b4d3c-7a00-7c3e-1b1a-0123456789ab",
            "../b4d3c-7a00-7c3e-9b1a-0123456789ab",
            "019b4d3c-7a00-7c3e-9b1a-0123456789a\n",
            "é19b4d3c-7a00-7c3e-9b1a-0123456789a",
        ] {
            assert_eq!(job_id_time(bad), None, "{bad:?}");
            assert!(status(bad).is_err() && stop(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_a_checked_request_becomes_a_command_and_it_travels_on_stdin() {
        let command = start(&request()).unwrap();
        assert_eq!(command.script, format!("{HELPER} job start"));
        assert!(!command.display.contains("shop"));
        let sent: JobRequest = serde_json::from_slice(&command.stdin.unwrap()).unwrap();
        assert!(sent == request());

        let change = |edit: fn(&mut JobRequest)| {
            let mut request = request();
            edit(&mut request);
            start(&request).is_err()
        };
        assert!(change(|r| r.id = "1".into()));
        assert!(change(|r| r.limits.seconds = 59));
        assert!(change(|r| r.limits.seconds = 86_401));
        assert!(change(|r| r.limits.memory_mib = 0));
        assert!(change(|r| r.limits.file_mib = 1025));
        assert!(change(|r| {
            r.work = JobWork::MeasureDump {
                database: DatabaseIdentity {
                    name: "shop host=203.0.113.9".into(),
                    owner: "owner-1".into(),
                },
            };
        }));
        assert!(change(|r| {
            r.work = JobWork::MeasureDump {
                database: DatabaseIdentity {
                    name: "shop".into(),
                    owner: "'".into(),
                },
            };
        }));
    }

    #[test]
    fn a_php_job_names_a_known_version_and_has_room_to_finish() {
        let install = JobRequest {
            work: JobWork::InstallPhp {
                version: PhpVersion::V8_4,
            },
            limits: JobLimits::PACKAGES,
            ..request()
        };
        let sent = String::from_utf8(start(&install).unwrap().stdin.unwrap()).unwrap();
        assert!(
            sent.contains(r#""work":{"kind":"install_php","version":"8.4"}"#),
            "{sent}"
        );
        for bad in ["8.2", "8.4-fpm", "../8.4"] {
            assert!(serde_json::from_str::<JobRequest>(&sent.replace("8.4", bad)).is_err());
        }
        let smaller: [fn(&mut JobLimits); 3] = [
            |limits| limits.seconds -= 1,
            |limits| limits.memory_mib -= 1,
            |limits| limits.file_mib -= 1,
        ];
        for edit in smaller {
            let mut request = install.clone();
            edit(&mut request.limits);
            assert!(start(&request).is_err());
        }
        assert!(install.work.kind().changes_packages() && !request().work.kind().changes_packages());
    }

    #[test]
    fn a_change_of_version_names_one_site_and_a_plain_health_page() {
        let change = |edit: fn(&mut u64, &mut String, &mut String)| {
            let (mut site, mut owner, mut health_path) = (7, "owner-1".to_owned(), "/up".to_owned());
            edit(&mut site, &mut owner, &mut health_path);
            JobRequest {
                work: JobWork::ChangePhp {
                    site,
                    owner,
                    version: PhpVersion::V8_5,
                    health_path,
                },
                limits: JobLimits::PACKAGES,
                ..request()
            }
        };
        let good = change(|_, _, _| {});
        let sent = String::from_utf8(start(&good).unwrap().stdin.unwrap()).unwrap();
        assert!(
            sent.contains(
                r#""work":{"kind":"change_php","site":7,"owner":"owner-1","version":"8.5","health_path":"/up"}"#
            ),
            "{sent}"
        );
        // It can install packages, so it needs the same room.
        let mut short = good.clone();
        short.limits.seconds -= 1;
        assert!(start(&short).is_err() && good.work.kind().changes_packages());
        for bad in [
            change(|site, _, _| *site = 0),
            change(|_, owner, _| *owner = "'".into()),
            change(|_, _, path| *path = "up".into()),
            change(|_, _, path| *path = "/../up".into()),
            change(|_, _, path| *path = "/up?a=1\n".into()),
        ] {
            assert!(start(&bad).is_err());
        }
    }

    /// A panel or a status file from before a field was added.
    #[test]
    fn an_older_status_and_a_newer_one_are_both_readable() {
        let old = format!(
            r#"{{"id":"{ID}","kind":"install_php","state":"succeeded","step":"installing","started_at":1,
            "updated_at":2,"finished_at":2,"bytes":0,"problem":null}}"#
        );
        let mut status: JobStatus = serde_json::from_str(&old).unwrap();
        assert_eq!((status.missing.len(), status.health, status.old_php), (0, None, None));
        // Nothing new is said about work that an older panel started.
        let said = serde_json::to_string(&status).unwrap();
        assert!(
            ["missing", "health", "old_php"]
                .iter()
                .all(|field| !said.contains(field))
        );

        status.old_php = Some(OldPhp {
            workers: 2,
            other: 1,
            ..OldPhp::default()
        });
        let said = serde_json::to_string(&status)
            .unwrap()
            .replace("\"web\":0", "\"moon\":0");
        let read: JobStatus = serde_json::from_str(&said).unwrap();
        assert_eq!(read.old_php.map(OldPhp::total), Some(3));
    }

    #[test]
    fn an_upload_cannot_add_settings_and_fits_the_agents_limit() {
        let backup = |edit: fn(&mut Upload)| {
            let mut upload = Upload {
                recipient: format!("age1{}", "q".repeat(58)),
                url: "https://s3.example.com/acme/shop.dump.age?uploadId=u&X-Amz-Expires=86400".into(),
                part_mib: 16,
                signatures: vec!["0a".repeat(32); MAX_PARTS],
            };
            edit(&mut upload);
            start(&JobRequest {
                work: JobWork::BackUp {
                    database: database(),
                    upload,
                },
                ..request()
            })
        };
        let largest = backup(|u| u.url += &"a".repeat(4000)).unwrap().stdin.unwrap();
        assert!(largest.len() < START_LIMIT, "{}", largest.len());

        let bad: [fn(&mut Upload); 12] = [
            |u| u.url += "\"\nurl = \"file:///etc/shadow",
            |u| u.url += "\\",
            |u| u.url += " ",
            |u| u.url = u.url.replace("https", "file"),
            |u| u.url = "https://s3.example.com/acme".into(),
            |u| u.signatures[1] = "\"".repeat(64),
            |u| u.signatures[1].truncate(63),
            |u| u.signatures.push("0a".repeat(32)),
            |u| u.signatures.clear(),
            |u| u.recipient = "AGE-SECRET-KEY-1".into(),
            |u| u.part_mib = 4,
            |u| u.part_mib = 129,
        ];
        for (at, edit) in bad.into_iter().enumerate() {
            assert!(backup(edit).is_err(), "{at}");
        }

        let upload = Upload {
            recipient: String::new(),
            url: "https://s3.example.com/a?uploadId=u".into(),
            part_mib: 16,
            signatures: vec!["aa".into(), "bb".into()],
        };
        assert_eq!(
            upload.part_url(2).as_deref(),
            Some("https://s3.example.com/a?uploadId=u&partNumber=2&X-Amz-Signature=bb")
        );
        assert_eq!((upload.part_url(0), upload.part_url(3)), (None, None));
    }

    #[test]
    fn answers_survive_the_trip_and_other_output_is_refused() {
        let status = JobStatus {
            id: ID.into(),
            kind: JobKind::MeasureDump,
            state: JobState::Failed,
            step: JobStep::Dumping,
            started_at: 1,
            updated_at: 2,
            finished_at: Some(2),
            bytes: 3,
            postgres: Some(18),
            problem: Some(JobProblem::TimeLimit),
            missing: vec!["gmp".into()],
            health: Some(500),
            old_php: None,
        };
        for answer in [
            JobAnswer::Job(status),
            JobAnswer::Busy { running: ID.into() },
            JobAnswer::Unknown,
        ] {
            let text = serde_json::to_string(&answer).unwrap();
            assert_eq!(JobAnswer::parse(&format!("{text}\n")), Some(answer));
        }
        assert_eq!(JobAnswer::parse("Error: Unknown operation"), None);
    }
}
