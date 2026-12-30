//! `site try`: a release answers beside the live one.

use std::process::{Command, Stdio};

use sokmo_engine::php::room::TRIAL;
use sokmo_engine::trial::{Trial, TriedPage};

use super::*;
use crate::change::trial::{Pace, try_release, why};
use crate::kept_answers::keep;

const NEXT: &str = "2222222bbbbbbb-8";
const TRIED: &str = "ask /run/app-1_trial/web.sock";

impl Server {
    pub(super) fn trial_properties(&self, args: &[&str]) -> String {
        let transient = self.trial.get().is_some() && !self.foreign.get();
        let value = if transient { "yes" } else { "no" };
        assert_eq!(args[1], "--property=Transient,Description,User");
        let path = format!("/run/systemd/transient/{}", args.last().unwrap());
        let properties = self.config(&path).unwrap().unwrap_or_else(|| {
            let version = self.trial.get().unwrap_or(OLD);
            format!("Description=app1.example.com trial of PHP {version} (Sokmo)\nUser=site_1")
        });
        format!("{properties}\nTransient={value}\n")
    }

    fn try_next(&self) -> Result<Trial> {
        self.try_folder(NEXT, "/up")
    }

    fn try_folder(&self, folder: &str, path: &str) -> Result<Trial> {
        let records = [self.record()];
        let (record, site, files, _) = crate::registered(self, &records, 1).unwrap();
        let pace = Pace {
            pause: Duration::ZERO,
            again: Duration::ZERO,
            patience: Duration::ZERO,
        };
        try_release(self, record, &site, &files, folder, &[path], &pace)
    }
}

fn answered(trial: Trial) -> (Option<u16>, bool) {
    let Trial::Asked { since, pages } = trial else {
        panic!("{trial:?}");
    };
    assert!(since > 1_700_000_000);
    let [TriedPage { path, status, passed }] = &pages[..] else {
        panic!("{pages:?}");
    };
    assert_eq!(path, "/up");
    (*status, *passed)
}

#[test]
fn a_release_is_asked_on_a_socket_of_its_own_and_then_nothing_is_left() {
    let server = Server::new();
    // The live site is broken, which is no reason against the release that repairs it.
    server.live.set([500, 500]);
    let trial = server.try_next().unwrap();
    keep("site-try", &trial);
    assert_eq!(answered(trial), (Some(200), true));
    server.untouched();
    let calls = server.calls.borrow();
    assert_eq!(calls.iter().filter(|call| *call == TRIED).count(), 3);
    // Neither the live socket, nor the web server, nor a worker or the scheduler.
    for call in calls.iter() {
        assert!(call.contains("app-1_trial"), "{call}");
        assert!(!call.contains("artisan") && !call.contains("BindsTo"), "{call}");
    }
    let start = calls.iter().find(|call| call.starts_with(SYSTEMD_RUN)).unwrap();
    let at = |text: &str| start.rfind(text).expect(text);
    assert!(at("OOMScoreAdjust=500") < at("OOMScoreAdjust=1000"));
    assert!(at("OOMScoreAdjust=1000") < at(" -- /usr/sbin/php-fpm8.4 "));
    for limit in ["MemoryMax=75%", "RuntimeMaxSec=120", "Slice=sokmo-sites.slice"] {
        assert!(start.contains(limit), "{limit}");
    }
}

#[test]
fn a_release_that_does_not_answer_well_fails() {
    // 1: no answer in time.
    for (tried, status) in [(500, Some(500)), (404, Some(404)), (302, Some(302)), (1, None)] {
        let server = Server::new();
        server.tried.set(tried);
        assert_eq!(answered(server.try_next().unwrap()), (status, false), "{tried}");
        server.untouched();
        // Why it failed is for the log of the deploy.
        let calls = server.calls.borrow();
        let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
        assert!(at("read the journal of app-1_trial") < at("stop app-1_trial.service"));
    }
    // One good answer is not enough.
    let server = Server::new();
    server.first.replace(vec![200, 200, 500]);
    assert_eq!(answered(server.try_next().unwrap()), (Some(500), false));
}

#[test]
fn a_release_gets_some_time_for_its_first_good_answer() {
    let server = Server::new();
    server.first.replace(vec![503, 1, 200, 503]);
    let records = [server.record()];
    let (record, site, files, _) = crate::registered(&server, &records, 1).unwrap();
    let pace = Pace {
        pause: Duration::ZERO,
        again: Duration::ZERO,
        ..Pace::default()
    };
    let trial = try_release(&server, record, &site, &files, NEXT, &["/up"], &pace).unwrap();
    assert_eq!(answered(trial), (Some(200), true));
    assert_eq!(server.called(TRIED), 4 + 3);
}

#[test]
fn a_server_without_room_says_so_and_starts_nothing() {
    let server = Server::new();
    let megabytes = 1024 * 1024;
    let slice = "/sys/fs/cgroup/sokmo.slice/sokmo-sites.slice/memory.max";
    let cases = [
        // The server itself.
        (format!("MemAvailable: {} kB\n", (TRIAL - 1) * 1024), Some(TRIAL - 1)),
        (format!("MemAvailable: {} kB\n", TRIAL * 1024), None),
        // What the sites may use together, without the cache of files.
        (
            format!(
                "MemAvailable: 900000 kB\n{}\nanon {}\nfile {}\nshmem {}\n",
                500 * megabytes,
                400 * megabytes,
                90 * megabytes,
                40 * megabytes
            ),
            Some(60),
        ),
        (
            format!(
                "MemAvailable: 900000 kB\n{}\nanon {}\nfile {}\nshmem 0\n",
                500 * megabytes,
                100 * megabytes,
                390 * megabytes
            ),
            None,
        ),
        ("MemAvailable: 900000 kB\nmax\nanon 1\nshmem 1\n".into(), None),
    ];
    server.set(slice, "");
    for (memory, free) in cases {
        server.memory.replace(format!("MemTotal: 4000000 kB\n{memory}"));
        server.forget_calls();
        let trial = server.try_next().unwrap();
        match free {
            Some(free) => {
                keep("site-try.no-memory", &trial);
                assert_eq!(trial, Trial::NoMemory { free, needed: TRIAL }, "{memory}");
                assert!(server.calls.borrow().is_empty(), "{memory}");
            }
            None => assert!(answered(trial).1, "{memory}"),
        }
    }
}

#[test]
fn a_second_php_that_does_not_start_says_nothing_about_the_release() {
    let does_not_start: [fn(&Server); 4] = [
        |server| server.tried.set(0),
        |server| server.tried.set(ENDS_AT_ONCE),
        |server| server.run_is_full.set(true),
        // Another service has the name, and it is not stopped.
        |server| server.set("/etc/systemd/system/app-1_trial.service", "[Service]\n"),
    ];
    for (n, change) in does_not_start.into_iter().enumerate() {
        let server = Server::new();
        change(&server);
        let trial = server.try_next().unwrap();
        keep("site-try.not-started", &trial);
        assert_eq!(trial, Trial::NotStarted, "{n}");
        assert_eq!(server.called("stop "), 0, "nothing runs: {n}");
        assert!(!server.exists("/run/app-1_trial.conf").unwrap(), "{n}");
    }
}

/// The trial is the first that the kernel ends, so this says nothing about the release.
#[test]
fn a_trial_without_memory_does_not_blame_the_release() {
    let kills: [fn(&Server); 2] = [
        |server| {
            server
                .trial_events
                .replace("oom 1\noom_kill 1\noom_group_kill 0\n".into());
        },
        // systemd ends the whole service then, and its group goes with it.
        |server| {
            server.kills.replace(vec![INVOCATION]);
        },
    ];
    for (n, kill) in kills.into_iter().enumerate() {
        for tried in [500, 1] {
            let server = Server::new();
            server.tried.set(tried);
            kill(&server);
            let trial = serde_json::to_value(server.try_next().unwrap()).unwrap();
            assert_eq!(trial["trial"], "out_of_memory", "{n} {tried}");
            server.untouched();
        }
    }
    // A kill of the trial before, in the same second, is not one of this trial.
    let server = Server::new();
    server.tried.set(500);
    server.kills.replace(vec!["11111111111111111111111111111111"]);
    assert_eq!(answered(server.try_next().unwrap()), (Some(500), false));
    // A release that answered well in the end did not need it.
    let server = Server::new();
    server.trial_events.replace("oom_kill 1\n".into());
    assert!(answered(server.try_next().unwrap()).1);
    // And no kill: the release is to blame.
    let server = Server::new();
    server.tried.set(500);
    server.trial_events.replace("oom 0\noom_kill 0\n".into());
    assert_eq!(answered(server.try_next().unwrap()), (Some(500), false));
}

#[test]
fn a_service_of_somebody_else_is_never_stopped() {
    let server = Server::new();
    server.set("/run/app-1_trial.conf", "cut off before systemd refused the name");
    server.trial.set(Some(OLD));
    server.foreign.set(true);
    settle(&server, &server.record()).unwrap();
    assert_eq!(server.called("stop "), 0);
    assert!(!server.exists("/run/app-1_trial.conf").unwrap());
}

#[test]
fn a_temporary_service_with_the_trial_name_is_left_alone() {
    for name in ["app-1_trial", "app-1-trial"] {
        for properties in [
            "Description=Another job\nUser=site_1",
            "Description=app1.example.com trial of PHP 8.4 (Sokmo)\nUser=someone_else",
        ] {
            let server = Server::new();
            let pool = format!("/run/{name}.conf");
            let unit = format!("/run/systemd/transient/{name}.service");
            server.set(&pool, "cut off before the trial started");
            server.set(&unit, properties);
            server.trial.set(Some(OLD));
            settle(&server, &server.record()).unwrap();
            assert_eq!(server.called("stop "), 0, "{name} {properties}");
            assert_eq!(server.file(&unit), properties);
            assert!(!server.exists(&pool).unwrap());
        }
    }
}

#[test]
fn a_trial_that_was_cut_off_ends_with_the_next_command() {
    let last = {
        let server = Server::new();
        server.try_next().unwrap();
        server.count.get()
    };
    let mut left = 0;
    for tried in [200, 500] {
        for moment in 1..=last {
            let server = Server::new();
            server.tried.set(tried);
            server.kill_at.set(moment);
            let _ = server.try_next();
            server.revive();
            left += usize::from(server.trial.get().is_some());
            // The next step of the deploy, and what a job does at its end.
            if moment % 2 == 0 {
                settle(&server, &server.record()).unwrap();
            } else {
                repair_all(&server).unwrap();
            }
            server.untouched();
            // The deploy right after it.
            server.tried.set(200);
            assert!(answered(server.try_next().unwrap()).1);
            server.untouched();
        }
    }
    assert!(left > 0, "no kill came while it ran");
}

#[test]
fn only_a_release_and_a_plain_path_are_tried() {
    let server = Server::new();
    for (folder, path) in [
        ("current", "/up"),
        ("../../etc", "/up"),
        (NEXT, "up"),
        (NEXT, "/../up"),
        (NEXT, "/up?x=$(id)"),
    ] {
        assert!(server.try_folder(folder, path).is_err(), "{folder} {path}");
    }
    assert!(server.calls.borrow().is_empty());
}

#[test]
fn a_reason_is_said_once_and_without_its_trace() {
    let said = "[25-Dec-2026 07:27:54] NOTICE: fpm is running, pid 8024\n\
        [24-Dec-2026 23:27:54 UTC] PHP Fatal error:  Uncaught Error: no()\nStack trace:\n#0 {main}\n\
        [24-Dec-2026 23:27:56 UTC] PHP Fatal error:  Uncaught Error: no()\nStack trace:\n#0 {main}\n\n\
        [previous exception] [object] (Error)\n";
    assert_eq!(
        why(said),
        [
            "PHP Fatal error:  Uncaught Error: no()",
            "Stack trace:",
            "[previous exception] [object] (Error)"
        ]
    );
    let many: String = (0..100).map(|n| format!("line {n}\n")).collect();
    let last = why(&many);
    assert_eq!((last.len(), last[19]), (20, "line 99"));
    // The newest one stays, also when it was the first one too.
    let last = format!("the error\n{many}the error\n");
    assert_eq!((why(&last).len(), why(&last)[19]), (20, "the error"));
}

/// With the pool file that sites really have, on the real program, where this machine has it. What the
/// service writes to standard error is its journal.
#[test]
fn a_real_php_fpm_writes_why_a_release_does_not_start() {
    let home = std::env::var("HOME").unwrap_or_default();
    let Some(fpm) = [
        "/usr/sbin/php-fpm8.4".to_owned(),
        format!("{home}/Library/Application Support/Herd/bin/php84-fpm"),
    ]
    .into_iter()
    .find(|path| std::path::Path::new(path).exists()) else {
        eprintln!("skipped: no php-fpm");
        return;
    };
    let server = Server::new();
    let records = [server.record()];
    let (_, site, files, _) = crate::registered(&server, &records, 1).unwrap();
    let dir = tempfile::Builder::new().prefix("try").tempdir_in("/tmp").unwrap();
    let path = |name: &str| dir.path().join(name).display().to_string();
    for folder in ["public".to_owned(), format!("run/{}", trial_name(&site))] {
        std::fs::create_dir_all(path(&folder)).unwrap();
    }
    std::fs::write(path("public/index.php"), "<?php this_function_does_not_exist();").unwrap();
    let pool = trial_pool(&site, &files.php.as_ref().unwrap().pool.contents).unwrap();
    std::fs::write(path("pool.conf"), pool.replace("/run/", &path("run/"))).unwrap();
    let mut service = Command::new(fpm)
        .args(["--nodaemonize", "--force-stderr", "--fpm-config", &path("pool.conf")])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let socket = format!("{}{}", dir.path().display(), trial_socket(&site));
    let give_up = Instant::now() + Duration::from_secs(20);
    while std::os::unix::net::UnixStream::connect(&socket).is_err() && Instant::now() < give_up {
        std::thread::sleep(Duration::from_millis(50));
    }
    let release = dir.path().display().to_string();
    let page = Page {
        domain: &site.domain,
        path: "/up",
        release: &release,
    };
    // SAFETY: getuid takes no arguments and only reads the real user ID.
    let uid = unsafe { libc::getuid() };
    let _ = crate::fastcgi::status(&socket, Some(uid), &page, Duration::from_secs(5));
    // SAFETY: the child has not been reaped, so its PID still belongs to it.
    unsafe { libc::kill(service.id() as i32, libc::SIGTERM) };
    let mut said = String::new();
    std::io::Read::read_to_string(service.stderr.as_mut().unwrap(), &mut said).unwrap();
    service.wait().unwrap();
    let why = why(&said);
    assert!(
        why[0].contains("Call to undefined function this_function_does_not_exist()"),
        "{said}"
    );
    assert!(!why.iter().any(|line| line.contains("fpm is running")), "{why:?}");
}
