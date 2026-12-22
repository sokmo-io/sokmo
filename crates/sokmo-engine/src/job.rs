//! Work that keeps running on a server when the panel or the SSH connection goes away.
//!
//! The panel sends one [`JobRequest`]. The agent runs it as a temporary systemd unit and keeps a
//! small [`JobStatus`] file, which the panel reads whenever it is back. The same ID never runs twice.
//!
//! A status holds only numbers, times and fixed words. Nothing from the request's secrets, the
//! work's data or another program's error text fits in it.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::agent::{DatabaseIdentity, HELPER};
use crate::{RemoteCommand, ValidationError};

/// The first sokmo-agent that runs jobs. An older one answers "Unknown operation".
pub const JOB_AGENT: (u64, u64, u64) = (0, 11, 0);

/// The first sokmo-agent that knows [`JobWork::BackUp`].
pub const BACKUP_AGENT: (u64, u64, u64) = (0, 12, 0);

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
}

impl JobWork {
    /// The kind to show and store.
    pub fn kind(&self) -> JobKind {
        match self {
            Self::MeasureDump { .. } => JobKind::MeasureDump,
            Self::BackUp { .. } => JobKind::BackUp,
        }
    }

    /// The database it reads.
    pub fn database(&self) -> &DatabaseIdentity {
        match self {
            Self::MeasureDump { database } | Self::BackUp { database, .. } => database,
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
    /// The largest file it may write. It can only write in the agent's job folder.
    pub file_mib: u32,
}

impl JobLimits {
    /// For a dump that is streamed: it needs time, but no disk.
    pub const STREAMED_DUMP: Self = Self {
        seconds: 6 * 60 * 60,
        memory_mib: 512,
        file_mib: 1,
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
        let database = self.work.database();
        let upload = match &self.work {
            JobWork::MeasureDump { .. } => true,
            JobWork::BackUp { upload, .. } => upload.valid(),
        };
        let valid = job_id_time(&self.id).is_some()
            && (60..=24 * 60 * 60).contains(&seconds)
            && (64..=4096).contains(&memory_mib)
            && (1..=1024).contains(&file_mib)
            && crate::database::is_identifier(&database.name)
            && crate::database::valid_owner(&database.owner)
            && upload;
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
}

/// The part of the work a job reached last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStep {
    /// Accepted; its unit is not working yet.
    Starting,
    /// Reading from `pg_dump`.
    Dumping,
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
}

impl JobProblem {
    /// What to tell a person.
    pub fn message(self) -> &'static str {
        match self {
            Self::NotStarted => "The server could not start the job.",
            Self::DumpFailed => "pg_dump stopped with an error. Check that PostgreSQL is running.",
            Self::TableLocked => "A table stayed locked by another session, such as a migration.",
            Self::UploadRefused => "The storage service refused the upload. Test the storage connection.",
            Self::UploadFailed => "The server could not send the backup to storage, also after several tries.",
            Self::TooLarge => "The database grew too much during the backup. Try again.",
            Self::TimeLimit => "It took longer than its time limit.",
            Self::MemoryLimit => "It needed more memory than its limit.",
            Self::Interrupted => "It was cut off, for example by a server restart.",
        }
    }
}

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

/// Stops a job and waits until it ended. A job that already ended keeps its result.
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

    fn request() -> JobRequest {
        JobRequest {
            id: ID.into(),
            work: JobWork::MeasureDump {
                database: DatabaseIdentity {
                    name: "shop".into(),
                    owner: "owner-1".into(),
                },
            },
            limits: JobLimits::STREAMED_DUMP,
        }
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
                    database: request().work.database().clone(),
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
