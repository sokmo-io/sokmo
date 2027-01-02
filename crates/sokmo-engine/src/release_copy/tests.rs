use super::*;
use crate::job::{JobAnswer, JobKind, JobLimits, JobProblem, JobRequest, JobStep, JobWork, Upload, start};
use crate::restore::Download;

fn copy() -> ReleaseCopy {
    ReleaseCopy {
        folder: "4f2a9c1-12".into(),
        sha256: "ab".repeat(32),
        bytes: 30 * MIB,
        files: 9_000,
        unpacked: 120 * MIB,
    }
}

fn request(work: JobWork, limits: JobLimits) -> JobRequest {
    JobRequest {
        id: "019b4d3c-7a00-7c3e-9b1a-0123456789ab".into(),
        work,
        limits,
    }
}

fn send(site: u64, owner: &str) -> JobRequest {
    let upload = Upload {
        recipient: format!("age1{}", "q".repeat(58)),
        url: "https://s3.example.com/a?uploadId=planted".into(),
        part_mib: 16,
        signatures: vec!["a".repeat(64)],
    };
    let work = JobWork::SendRelease {
        site,
        owner: owner.into(),
        upload,
    };
    request(work, JobLimits::SEND_RELEASE)
}

fn take(edit: impl FnOnce(&mut ReleaseCopy, &mut Download)) -> JobRequest {
    let mut release = copy();
    let mut download = Download {
        url: "https://s3.example.com/a?planted".into(),
        bytes: 31 * MIB,
        file_key: "0a".repeat(16),
    };
    edit(&mut release, &mut download);
    let work = JobWork::TakeRelease {
        site: 7,
        owner: "owner-7".into(),
        release,
        download,
    };
    request(work, JobLimits::TAKE_RELEASE)
}

#[test]
fn only_a_checked_request_is_sent() {
    let command = start(&send(7, "owner-7")).unwrap();
    assert!(command.script.ends_with(" job start") && !command.script.contains("planted"));
    let sent = String::from_utf8(command.stdin.unwrap()).unwrap();
    assert!(
        sent.contains(r#""work":{"kind":"send_release","site":7,"owner":"owner-7","upload":{"#),
        "{sent}"
    );
    assert!(start(&send(0, "owner-7")).is_err() && start(&send(7, "owner 7")).is_err());
    let mut other = send(7, "owner-7");
    if let JobWork::SendRelease { upload, .. } = &mut other.work {
        upload.url.push('"');
    }
    assert!(start(&other).is_err());

    assert_eq!(take(|_, _| {}).work.kind(), JobKind::TakeRelease);
    assert!(start(&take(|_, _| {})).is_ok());
    let edits: [fn(&mut ReleaseCopy, &mut Download); 10] = [
        |release, _| release.folder = "../4f2a9c1".into(),
        |release, _| release.folder = "-rf".into(),
        |release, _| release.sha256 = "AB".repeat(32),
        |release, _| release.sha256.truncate(63),
        |release, _| release.bytes = 0,
        |release, _| release.bytes = MOST_PACKED + 1,
        |release, _| release.files = MOST_FILES + 1,
        |release, _| release.unpacked = MOST_UNPACKED + 1,
        |_, download| download.file_key = "0A".repeat(16),
        |_, download| download.url = "file:///etc/shadow?".into(),
    ];
    for (number, edit) in edits.into_iter().enumerate() {
        assert!(start(&take(edit)).is_err(), "{number}");
    }
}

#[test]
fn the_largest_release_fits_into_the_file_that_the_job_may_write() {
    let mut largest = take(|release, _| release.bytes = MOST_PACKED);
    assert!(start(&largest).is_ok());
    largest.limits.file_mib -= 1;
    assert!(start(&largest).is_err());
}

#[test]
fn neither_keeps_the_other_jobs_waiting_for_more_than_an_hour() {
    for mut request in [send(7, "owner-7"), take(|_, _| {})] {
        request.limits.seconds = 60 * 60;
        assert!(start(&request).is_ok());
        request.limits.seconds += 1;
        assert!(start(&request).is_err());
    }
}

#[test]
fn both_kinds_need_the_agent_that_can_keep_a_site_asleep() {
    assert_eq!(RELEASE_COPY_AGENT, (0, 24, 0));
    for request in [send(7, "owner-7"), take(|_, _| {})] {
        let kind = request.work.kind();
        assert!(!kind.builds() && !kind.changes_packages() && request.work.database().is_none());
    }
}

#[test]
fn the_answer_names_the_release_and_its_digest() {
    let answer = format!(
        r#"{{"answer":"job","id":"019b4d3c-7a00-7c3e-9b1a-0123456789ab","kind":"send_release","state":"succeeded",
        "step":"sending_release","started_at":1,"updated_at":2,"finished_at":3,"bytes":31457280,"problem":null,
        "release_copy":{}}}"#,
        serde_json::to_string(&copy()).unwrap()
    );
    let Ok(JobAnswer::Job(job)) = JobAnswer::parse(&answer) else {
        unreachable!("not readable");
    };
    assert_eq!((job.kind, job.step), (JobKind::SendRelease, JobStep::SendingRelease));
    assert_eq!(job.release_copy, Some(copy()));
}

#[test]
fn a_problem_speaks_of_the_release_and_not_of_a_backup() {
    for problem in [
        JobProblem::NoLiveRelease,
        JobProblem::ReleaseChanged,
        JobProblem::ReleaseUnreadable,
        JobProblem::ReleaseUnsafe,
        JobProblem::UploadRefused,
        JobProblem::UploadPartLimit,
        JobProblem::UploadFailed,
        JobProblem::DownloadRefused,
        JobProblem::DownloadFailed,
        JobProblem::TooLarge,
        JobProblem::BackupDamaged,
        JobProblem::BackupKey,
        JobProblem::DiskSpace,
        JobProblem::DiskFiles,
        JobProblem::SiteChanged,
        JobProblem::TimeLimit,
    ] {
        let message = problem.message_for_release();
        assert!(
            !message.contains("backup") && !message.contains("database"),
            "{message}"
        );
    }
    let same = JobProblem::ReleaseUnsafe;
    assert_eq!(same.message(), same.message_for_release());
}
