use sokmo_engine::horizon::{HorizonStatus, Runs};
use sokmo_engine::redis::{OtherKeys, QueueJobs};

use super::*;

impl Server {
    fn holding(keys: &[(&str, &'static str, i64)]) -> Self {
        let server = Self::new();
        server.set(1, 64).unwrap();
        let keys = keys.iter().map(|(key, kind, size)| ((*key).to_owned(), (*kind, *size)));
        server.keys.replace(keys.collect());
        server
    }

    fn others(&self, question: &RedisQuestion) -> Option<OtherKeys> {
        status(self, &self.records().unwrap(), 1, Some(question))
            .unwrap()
            .others
    }

    /// Site 1 with Horizon.
    fn with_horizon(&self) {
        let mut record = self.records().unwrap().remove(0);
        record.site.horizon = true;
        record.save(self).unwrap();
    }

    fn process(&self, pid: u32, group: &str, words: &[&str]) {
        let dir = self.locks.path().join("proc").join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cgroup"), format!("0::/{group}\n")).unwrap();
        std::fs::write(dir.join("cmdline"), words.join("\0") + "\0").unwrap();
    }
}

#[test]
fn each_queue_says_what_it_holds() {
    let server = Server::holding(&[
        ("shop-queues:default", "list", 5),
        ("shop-queues:default:notify", "wake", 5),
        ("shop-queues:default:delayed", "zset", 2),
        ("shop-queues:mail:reserved", "zset", 9),
        ("shop-queues:mail for ann@example.com", "list", 1),
    ]);
    let status = server.status(1);
    let queue = |name: Option<&str>, waiting, later, working| QueueJobs {
        name: name.map(str::to_owned),
        waiting,
        later,
        working,
    };
    assert_eq!(
        status.queues.unwrap(),
        [
            queue(Some("mail"), 0, 0, 9),
            queue(Some("default"), 5, 2, 0),
            // The app can put anything into a name, and that stays on the server.
            queue(None, 1, 0, 0)
        ]
    );
    assert_eq!(status.jobs, Some(17));
    // Nobody asked.
    assert_eq!(status.others, None);
}

#[test]
fn a_queue_may_end_like_the_word_before_it() {
    let server = Server::holding(&[
        ("shop-queues:myqueues", "list", 3),
        ("shop-queues:myqueues:notify", "wake", 3),
        ("shop-queues:myqueues:delayed", "zset", 4),
        ("shop-queues:myqueues:reserved", "zset", 2),
    ]);
    let mine = QueueJobs {
        name: Some("myqueues".into()),
        waiting: 3,
        later: 4,
        working: 2,
    };
    assert_eq!(server.status(1).queues, Some(vec![mine]));
}

/// `myqueues:notify` is a queue too, and its jobs are in the list that wakes the workers of `myqueues`.
#[test]
fn a_job_between_two_marks_is_not_removed() {
    for size in [3, 25_000] {
        let server = Server::holding(&[("queues:myqueues:notify", "mixed", size)]);
        let (result, left) = server.remove(1);
        assert_eq!(problem(result), JobProblem::RedisInUse);
        assert_eq!(left, Some(size.unsigned_abs()));
        let server = Server::holding(&[("queues:myqueues:notify", "wake", size)]);
        assert_eq!(server.remove(1).1, None);
        assert!(!server.exists(&registry::redis_path(1)).unwrap());
    }
}

#[test]
fn the_word_of_the_app_is_not_told_as_a_queue() {
    let server = Server::holding(&[("customer42-queues:delayed", "zset", 2)]);
    let rest = QueueJobs {
        later: 2,
        ..QueueJobs::default()
    };
    assert_eq!(server.status(1).queues, Some(vec![rest]));
}

/// More than one answer of Redis may have.
#[test]
fn long_names_that_are_no_queue_keep_nobody_from_a_removal() {
    let long = "x".repeat(2048);
    let names: Vec<_> = (0..10_000).map(|n| format!("queues:{n}:{long}")).collect();
    let mut keys: Vec<_> = names.iter().map(|name| (name.as_str(), "string", 1)).collect();
    for kind in ["string", "zset"] {
        keys.iter_mut().for_each(|key| key.1 = kind);
        let server = Server::holding(&keys);
        assert_eq!(server.status(1).jobs, Some(0));
        assert!(server.remove(1).0.is_ok());
        let queue = [
            ("queues:a", "list", 4),
            ("queues:a:delayed", "zset", 2),
            ("queues:a:reserved", "zset", 1),
        ];
        let server = Server::holding(&[&keys[..], &queue].concat());
        assert_eq!(server.status(1).jobs, Some(7));
        assert_eq!(server.remove(1).1, Some(7));
    }
}

#[test]
fn an_answer_has_no_end_of_queues() {
    let names: Vec<_> = (0..70).map(|n| format!("queues:q{n}")).collect();
    let keys: Vec<_> = names.iter().map(|name| (name.as_str(), "list", 2)).collect();
    let status = Server::holding(&keys).status(1);
    let queues = status.queues.unwrap();
    assert_eq!(queues.len(), 51);
    assert_eq!((queues[50].name.as_deref(), queues[50].waiting), (None, 40));
    assert_eq!(status.jobs, Some(140));
}

#[test]
fn only_what_nobody_knows_is_another_key() {
    let keys = [
        ("shop-queues:default", "list", 5),
        ("shop-horizon:masters", "zset", 1),
        ("shop-cache-framework/schedule-0a1b", "text", 1),
        ("shop-cache-laravel_unique_job:App", "text", 1),
        ("shop-cart:7", "text", 1),
        ("shop-horizon-of-events", "text", 1),
    ];
    let server = Server::holding(&keys);
    let others = |count, whole| Some(OtherKeys { count, whole });
    assert_eq!(server.others(&RedisQuestion::default()), others(2, true));
    let own = RedisQuestion {
        horizon_prefix: Some("shop-horizon".into()),
        ..RedisQuestion::default()
    };
    assert_eq!(server.others(&own), others(1, true));
    // The cache is all that this database has.
    let cache = RedisQuestion {
        cache_database: Some(0),
        ..RedisQuestion::default()
    };
    assert_eq!(server.others(&cache), others(0, true));
    let status = status(&server, &server.records().unwrap(), 1, Some(&cache)).unwrap();
    assert_eq!(status.jobs, Some(0));
    // Its removal looks everywhere.
    assert_eq!(server.remove(1).1, Some(5));
    // Nothing begins with an empty word.
    let empty = RedisQuestion {
        horizon_prefix: Some(String::new()),
        ..RedisQuestion::default()
    };
    assert_eq!(server.others(&empty), others(2, true));
    // Redis moves its keys meanwhile, and names one again.
    server.again.set(true);
    assert_eq!(server.others(&RedisQuestion::default()), others(2, true));
    server.again.set(false);
    // Time is up after the first of two looks.
    server.slow.set(true);
    assert_eq!(server.others(&RedisQuestion::default()), others(1, false));
}

#[test]
fn there_are_never_more_other_keys_than_keys() {
    let server = Server::holding(&[("cart", "text", 1), ("price", "text", 1), ("visits", "text", 1)]);
    // The app gives them other names during the look.
    server.again.set(true);
    server.renames.set(true);
    let three = OtherKeys { count: 3, whole: true };
    assert_eq!(server.others(&RedisQuestion::default()), Some(three));
}

#[test]
fn a_question_is_checked() {
    assert_eq!(question(b"").unwrap(), None);
    let asked = question(br#"{"cache_database":1,"horizon_prefix":"shop-horizon:"}"#).unwrap();
    assert_eq!(asked.unwrap().cache_database, Some(1));
    for bad in ["1", r#"{"cache_database":-1}"#, r#"{"other":1}"#] {
        assert!(question(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn the_status_says_what_works_on_the_jobs() {
    let server = Server::new();
    server.set(1, 64).unwrap();
    assert_eq!(server.status(1).horizon, None);
    server.with_horizon();
    assert_eq!(server.status(1).horizon, Some(HorizonStatus::default()));

    let unit = format!("sokmo.slice/sokmo-sites.slice/{}-worker@1.service", server.slug(1));
    let app = ["/usr/bin/php8.4", "./artisan"];
    server.process(50, &unit, &[app[0], app[1], "horizon"]);
    server.process(
        51,
        &unit,
        &[
            app[0],
            "artisan",
            "horizon:supervisor",
            "a",
            "redis",
            "--queue=default,mail",
        ],
    );
    for (pid, queue) in [(52, "--queue=mail"), (53, "--queue=default,a b")] {
        server.process(pid, &unit, &[app[0], "artisan", "horizon:work", "redis", queue]);
    }
    // Of another site, and one that somebody started by hand.
    let other = format!("sokmo.slice/sokmo-sites.slice/{}-worker@1.service", server.slug(2));
    server.process(54, &other, &[app[0], "artisan", "horizon:work", "redis", "--queue=x"]);
    server.process(
        55,
        "user.slice/session-1.scope",
        &[app[0], "artisan", "horizon:work", "redis", "--queue=y"],
    );
    let found = server.status(1).horizon.unwrap();
    assert_eq!((found.runs, found.processes), (Runs::Horizon, 2));
    assert_eq!(found.queues, ["default", "mail"]);

    // After a roll back to a release without it.
    for pid in 50..54 {
        std::fs::remove_dir_all(server.locks.path().join(format!("proc/{pid}"))).unwrap();
    }
    server.process(60, &unit, &[app[0], app[1], "queue:work", "--max-time=3600"]);
    assert_eq!(server.status(1).horizon.unwrap().runs, Runs::UsualWorker);
}
