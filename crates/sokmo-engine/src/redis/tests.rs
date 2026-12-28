#![allow(clippy::unwrap_used)]

use super::*;
use crate::job::{JobAnswer, JobKind, JobLimits, JobProblem, JobRequest, JobWork, start};
use crate::{Runtime, Workers};

fn site() -> SiteTarget {
    SiteTarget {
        id: 7,
        database: "site_7".into(),
        domain: "shop.example.com".into(),
        runtime: Runtime::Rust,
        php: None,
        php_settings: Default::default(),
        php_extensions: Default::default(),
        binary_name: "shop".into(),
        user: "site_7".into(),
        base_dir: "/home/site_7/shop".into(),
        port: 8007,
        health_path: "/up".into(),
        aliases: Vec::new(),
        www_redirect: false,
        redirects: Vec::new(),
        arrival: Default::default(),
        protection: Default::default(),
        workers: Workers::default(),
    }
}

#[test]
fn the_files_have_the_site_and_its_limit() {
    let [config, unit] = files(&site(), 64).unwrap();
    assert_eq!(config.path, "/etc/sokmo-redis/shop.conf");
    assert_eq!(unit.path, "/etc/systemd/system/shop-redis.service");
    let has = |file: &SiteFile, line: &str| assert!(file.contents.lines().any(|one| one == line), "{line}");
    for line in [
        "port 0",
        "unixsocket /run/shop-redis/redis.sock",
        "dir /var/lib/sokmo-redis/shop",
        "maxmemory 64mb",
        "maxmemory-policy volatile-lru",
        "appendonly yes",
    ] {
        has(&config, line);
    }
    for line in [
        "User=site_7",
        "Group=site_7",
        "ExecStartPre=-/usr/sbin/sokmo-agent redis mend",
        "ExecStart=/usr/bin/valkey-server /etc/sokmo-redis/shop.conf --supervised systemd --daemonize no",
        "RuntimeDirectory=shop-redis",
        "RuntimeDirectoryMode=0700",
        "StateDirectory=sokmo-redis/shop",
        "StateDirectoryMode=0700",
        "MemoryMax=160M",
        "RestrictAddressFamilies=AF_UNIX",
        "PrivateNetwork=yes",
    ] {
        has(&unit, line);
    }
    // systemd would mount the program over itself, and after an update `updates` could not see the old file.
    let exec = unit.contents.lines().find_map(|line| line.strip_prefix("ExecPaths="));
    assert_eq!(exec, Some("/usr"));
    // systemd stops in the other order, so the app and every worker it can get end first.
    let before = unit
        .contents
        .lines()
        .find_map(|line| line.strip_prefix("Before="))
        .unwrap();
    let before: Vec<_> = before.split(' ').collect();
    assert_eq!(before.len(), usize::from(MAX_WORKERS) + 2);
    assert!(before.contains(&"shop-web.service") && before.contains(&"shop-worker@8.service"));
    for file in [config, unit] {
        assert!(!file.contents.contains("{{") && file.contents.ends_with('\n'));
    }
}

#[test]
fn the_limits_leave_room_for_the_sites() {
    for (memory, most) in [(957, 64), (1963, 256), (3915, 512), (7937, 1024), (15990, 2048)] {
        assert_eq!(most_for_all(memory), most, "{memory}");
    }
    assert_eq!((kept_free(32), memory_max(32), disk(32)), (70, 96, 96));
    assert!((LEAST_LIMIT..=MOST_LIMIT).all(|limit| memory_max(limit) > kept_free(limit)));
}

fn request(work: JobWork, limits: JobLimits) -> JobRequest {
    JobRequest {
        id: "019b4d3c-7a00-7c3e-9b1a-0123456789ab".into(),
        work,
        limits,
    }
}

#[test]
fn only_a_checked_request_is_sent() {
    let set = |site, owner: &str, limit_mb| {
        let work = JobWork::SetRedis {
            site,
            owner: owner.into(),
            limit_mb,
        };
        start(&request(work, JobLimits::PACKAGES))
    };
    let command = set(7, "owner-7", 64).unwrap();
    assert!(command.script.ends_with(" job start"));
    let sent = String::from_utf8(command.stdin.unwrap()).unwrap();
    assert!(
        sent.contains(r#""work":{"kind":"set_redis","site":7,"owner":"owner-7","limit_mb":64}"#),
        "{sent}"
    );
    assert!(set(7, "owner-7", 16).is_ok() && set(7, "owner-7", 1024).is_ok());
    assert!(set(7, "owner-7", 15).is_err() && set(7, "owner-7", 1025).is_err());
    assert!(set(0, "owner-7", 64).is_err() && set(7, "owner 7", 64).is_err());

    let remove = |only_begun| JobWork::RemoveRedis {
        site: 7,
        owner: "owner-7".into(),
        only_begun,
    };
    for (only_begun, says) in [
        (false, r#""owner":"owner-7"}"#),
        (true, r#""owner":"owner-7","only_begun":true}"#),
    ] {
        let command = start(&request(remove(only_begun), JobLimits::PACKAGES)).unwrap();
        let sent = String::from_utf8(command.stdin.unwrap()).unwrap();
        assert!(sent.contains(says), "{sent}");
    }
    // Both change files outside the folder of jobs, so they need the limits of such a job.
    assert!(start(&request(remove(false), JobLimits::DATABASE)).is_err());
    assert_eq!(remove(false).kind(), JobKind::RemoveRedis);
    assert!(status(7).script.ends_with(" redis status 7"));
}

#[test]
fn an_answer_says_what_the_app_needs() {
    let answer = r#"{"answer":"job","id":"019b4d3c-7a00-7c3e-9b1a-0123456789ab","kind":"set_redis",
        "state":"succeeded","step":"installing","started_at":1,"updated_at":2,"finished_at":3,"bytes":0,"problem":null,
        "redis":{"version":"9.0.6","limit_mb":64,"socket":"/run/shop-redis/redis.sock"}}"#;
    let Ok(JobAnswer::Job(job)) = JobAnswer::parse(answer) else {
        unreachable!("not readable");
    };
    let ready = job.redis.unwrap();
    assert_eq!((ready.version.as_str(), ready.limit_mb), ("9.0.6", 64));
    assert_eq!(ready.socket, socket("shop"));
    // A site without a Redis, and one whose Redis is away.
    let none: RedisStatus = serde_json::from_str(r#"{"running":false}"#).unwrap();
    assert_eq!(none, RedisStatus::default());
}

#[test]
fn a_problem_speaks_of_redis_and_not_of_databases() {
    for problem in [
        JobProblem::ForeignRedis,
        JobProblem::RedisInUse,
        JobProblem::RedisTooFull,
        JobProblem::ServerTooSmall,
        JobProblem::DiskSpace,
        JobProblem::NotStarted,
    ] {
        assert!(!problem.message_for_redis().contains("database"), "{problem:?}");
    }
    assert_eq!(
        JobProblem::RedisInUse.message(),
        JobProblem::RedisInUse.message_for_redis()
    );
    assert_eq!(JobProblem::SiteBusy.message(), JobProblem::SiteBusy.message_for_redis());
}
