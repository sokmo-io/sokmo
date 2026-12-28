use std::fs;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use super::*;
use crate::fastcgi;

const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;

fn kept(megabytes: u64, files: u64) -> Kept {
    Kept {
        bytes: megabytes * MB,
        files,
    }
}

/// PHP on the third deploy of a small app without a reload, as it was measured.
fn cache() -> Cache {
    let releases = [("a", kept(11, 452)), ("b", kept(11, 452)), ("live", kept(11, 452))];
    Cache {
        full: false,
        used: 49 * MB,
        free: 207 * MB,
        wasted: 0,
        names: 2662,
        most_names: 32531,
        releases: releases.map(|(name, kept)| (name.into(), kept)).into(),
        through_current: 0,
        changed: 0,
        settings: 0,
        preloads: false,
        jit: false,
        apcu: false,
    }
}

#[test]
fn php_goes_on_while_nothing_speaks_against_it() {
    assert_eq!(cache().why_not("live", 4 * GB, 3), None);
    assert_eq!(
        cache().in_words(),
        "its OPcache holds 3 releases and has 207 MB of 256 MB free"
    );
}

#[test]
fn each_reason_alone_is_enough_for_a_reload() {
    type Change = fn(&mut Cache);
    let cases: [(Change, &str); 8] = [
        (|cache| cache.full = true, "is full"),
        (|cache| cache.settings = 1, "settings changed"),
        (|cache| cache.changed = 1, "outside of the releases"),
        (|cache| cache.through_current = 1, "folder current"),
        (|cache| cache.preloads = true, "opcache.preload"),
        (|cache| cache.jit = true, "opcache.jit"),
        (|cache| cache.apcu = true, "APCu"),
        // What was thrown away takes room too.
        (|cache| cache.wasted = 400 * MB, "older releases"),
    ];
    for (change, reason) in cases {
        let mut cache = cache();
        change(&mut cache);
        let why = cache.why_not("live", 4 * GB, 1).expect(reason);
        assert!(why.contains(reason), "{why}");
    }
}

/// The rest of this release and the whole next one have to fit. A small part of the live one is there right after
/// its deploy, so the largest one counts.
#[test]
fn the_next_release_has_to_fit() {
    let large = |free: u64, names: u64| Cache {
        free: free * MB,
        names: 32531 - names,
        releases: [("old".into(), kept(80, 4000)), ("live".into(), kept(20, 900))].into(),
        ..cache()
    };
    let goes_on = |cache: Cache| cache.why_not("live", 64 * GB, 1).is_none();
    assert!(goes_on(large(200, 16_000)));
    assert!(
        !goes_on(large(199, 16_000)),
        "no room for two times 80 MB and a quarter"
    );
    assert!(
        !goes_on(large(200, 15_999)),
        "no room for two times 4,000 files with two names"
    );
}

#[test]
fn older_releases_get_a_tenth_of_the_memory_and_all_sites_share_it() {
    let older = |count: u64| Cache {
        releases: (0..count)
            .map(|n| (format!("old{n}"), kept(8, 100)))
            .chain([("live".into(), kept(100, 100))])
            .collect(),
        free: 250 * MB,
        ..cache()
    };
    // Each takes 10 MB. The live one is no older one.
    for (count, memory, sites, goes_on) in [
        (10, 1000, 1, true),
        (11, 1000, 1, false),
        (5, 1000, 2, true),
        (6, 1000, 2, false),
        (0, 1000, 400, true),
        (1, 1000, 400, false),
        // An answer that nobody expects must not divide by nothing.
        (1, 1000, 0, true),
    ] {
        let why = older(count).why_not("live", memory * MB, sites);
        assert_eq!(why.is_none(), goes_on, "{count} {memory} {sites}: {why:?}");
    }
    let why = older(11).why_not("live", 1000 * MB, 1).unwrap();
    assert_eq!(
        why,
        "its OPcache holds 110 MB of older releases, and this server has room for 100 MB"
    );
}

/// The site can answer anything here.
#[test]
fn numbers_that_make_no_sense_end_in_a_reload() {
    let mut cache = cache();
    cache.releases.insert(
        "x".into(),
        Kept {
            bytes: u64::MAX,
            files: u64::MAX,
        },
    );
    cache.releases.insert(
        "y".into(),
        Kept {
            bytes: u64::MAX,
            files: u64::MAX,
        },
    );
    cache.wasted = u64::MAX;
    assert!(cache.why_not("live", u64::MAX, u64::MAX).is_some());
    cache.releases.clear();
    cache.used = u64::MAX;
    cache.free = u64::MAX;
    cache.in_words();
}

struct Php {
    fpm: Child,
    dir: tempfile::TempDir,
}

impl Drop for Php {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.fpm.id().to_string()).status();
        let _ = self.fpm.wait();
    }
}

impl Php {
    /// The real program, where this machine has it.
    fn start(options: &[&str]) -> Option<Self> {
        let herd = format!(
            "{}/Library/Application Support/Herd/bin/php85-fpm",
            std::env::var("HOME").unwrap_or_default()
        );
        let fpm = ["/usr/sbin/php-fpm8.5", &herd].map(PathBuf::from);
        let Some(fpm) = fpm.into_iter().find(|path| path.exists()) else {
            eprintln!("skipped: no php-fpm");
            return None;
        };
        let dir = tempfile::Builder::new().prefix("cache").tempdir_in("/tmp").unwrap();
        // A link on a Mac, and PHP names the place itself.
        let base = dir.path().canonicalize().unwrap();
        for release in ["one", "two"] {
            fs::create_dir_all(base.join("releases").join(release)).unwrap();
        }
        fs::create_dir(base.join("shared")).unwrap();
        for (file, text) in [
            ("releases/one/a.php", "<?php echo 'one';"),
            (
                "releases/two/a.php",
                "<?php require __DIR__.'/b.php'; if (is_file($c = dirname(__DIR__, 2).'/shared/c.php')) require $c;",
            ),
            ("releases/two/b.php", "<?php function b() { return 'two'; } echo b();"),
            ("settings", ""),
            ("look.php", LOOK),
            ("compile.php", COMPILE),
        ] {
            fs::write(base.join(file), text).unwrap();
        }
        let pool = base.join("pool.conf");
        fs::write(
            &pool,
            format!(
                "[global]\nerror_log = /dev/null\n[x]\nlisten = {}\npm = static\npm.max_children = 1\n\
                 php_admin_value[opcache.validate_timestamps] = 0\n\
                 php_admin_value[opcache.file_update_protection] = 0\n",
                base.join("web.sock").display()
            ),
        )
        .unwrap();
        let fpm = Command::new(fpm)
            .args(options.iter().flat_map(|option| ["-d", option]))
            .args(["-n", "--nodaemonize", "--fpm-config"])
            .arg(&pool)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let php = Self { fpm, dir };
        let give_up = Instant::now() + Duration::from_secs(20);
        while UnixStream::connect(php.path("web.sock")).is_err() && Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(50));
        }
        Some(php)
    }

    fn path(&self, name: &str) -> String {
        let base = self.dir.path().canonicalize().unwrap();
        base.join(name).display().to_string()
    }

    fn run(&self, file: &str, since: u64) -> String {
        self.run_from(file, since, 0)
    }

    fn compile(&self, from: u64) -> Compiled {
        let said = self.run_from("compile.php", 0, from);
        serde_json::from_str(&said).unwrap_or_else(|error| panic!("{error}: {said}"))
    }

    fn run_from(&self, file: &str, since: u64, from: u64) -> String {
        let base = self.path("");
        let values = [
            ("SOKMO_BASE", base.trim_end_matches('/')),
            ("SOKMO_SINCE", &since.to_string()),
            ("SOKMO_SETTINGS", &self.path("settings")),
            ("SOKMO_LIVE", "one"),
            ("SOKMO_NEXT", "next"),
            ("SOKMO_FROM", &from.to_string()),
        ];
        fastcgi::script(
            &self.path("web.sock"),
            &self.path(file),
            &values,
            Duration::from_secs(10),
        )
        .unwrap()
    }

    fn look(&self, since: u64) -> Cache {
        let said = self.run("look.php", since);
        serde_json::from_str(&said).unwrap_or_else(|error| panic!("{error}: {said}"))
    }
}

/// Every file of the test is older than this, and none is newer than the other.
const LATER: u64 = 4_000_000_000;

#[test]
fn a_real_php_says_what_it_holds() {
    let Some(php) = Php::start(&[]) else { return };
    let empty = php.look(LATER);
    assert!(empty.releases.is_empty(), "{empty:?}");
    assert!(empty.free > 100 * MB && empty.most_names > 10_000 && !empty.full);
    assert_eq!((empty.changed, empty.settings, empty.through_current), (0, 0, 0));
    assert!(!empty.preloads && !empty.jit && !empty.apcu && empty.shares().is_none());

    assert_eq!(
        (php.run("releases/one/a.php", 0), php.run("releases/two/a.php", 0)),
        ("one".into(), "two".into())
    );
    let both = php.look(LATER);
    let files: Vec<_> = both
        .releases
        .iter()
        .map(|(name, kept)| (name.as_str(), kept.files))
        .collect();
    assert_eq!(files, [("one", 1), ("two", 2)]);
    assert!(both.releases["two"].bytes > both.releases["one"].bytes && both.used > empty.used);

    // PHP really goes on with the old files, which is why all of this is there.
    fs::write(php.path("releases/one/a.php"), "<?php echo 'new';").unwrap();
    assert_eq!(php.run("releases/one/a.php", 0), "one");
}

#[test]
fn a_file_outside_of_the_releases_counts_when_it_changed_or_is_gone() {
    let Some(php) = Php::start(&[]) else { return };
    fs::write(php.path("shared/c.php"), "<?php").unwrap();
    php.run("releases/two/a.php", 0);
    assert_eq!(php.look(LATER).changed, 0);
    // This file and the script itself.
    assert_eq!(php.look(1).changed, 2);
    assert!(php.look(1).settings > 0 && php.look(LATER).settings == 0);
    fs::remove_file(php.path("shared/c.php")).unwrap();
    assert_eq!(php.look(LATER).changed, 1);
    fs::remove_file(php.path("settings")).unwrap();
    assert_eq!(php.look(LATER).settings, 1);
}

#[test]
fn an_app_that_loads_files_through_current_is_seen() {
    let Some(php) = Php::start(&[]) else { return };
    let current = php.path("current");
    std::os::unix::fs::symlink("releases/one", &current).unwrap();
    assert_eq!(php.run("current/a.php", 0), "one");
    assert_eq!(php.look(LATER).through_current, 1);
    // And this is what it would get after a deploy.
    fs::remove_file(&current).unwrap();
    std::os::unix::fs::symlink("releases/two", &current).unwrap();
    assert_eq!(php.run("current/a.php", 0), "one");
}

#[test]
fn a_real_php_compiles_the_files_of_the_next_release_and_runs_none() {
    let Some(php) = Php::start(&[]) else { return };
    let write = |file: &str, text: &str| {
        fs::create_dir_all(Path::new(&php.path(file)).parent().unwrap()).unwrap();
        fs::write(php.path(file), text).unwrap();
    };
    let mark = php.path("ran");
    for name in ["gone", "wrong", "twice", "same", "good"] {
        write(&format!("releases/one/{name}.php"), "<?php");
        php.run(&format!("releases/one/{name}.php"), 0);
    }
    php.run("releases/one/a.php", 0);
    write("releases/next/a.php", &format!("<?php touch('{mark}');"));
    write("releases/next/wrong.php", "<?php this is wrong(;");
    // Each request of the app loads only one of these.
    write("releases/next/same.php", "<?php function same() {} class Same {}");
    write("releases/next/twice.php", "<?php function same() {} class Same {}");
    write("releases/next/good.php", "<?php class Good extends NotThere {}");
    write("releases/next/unused.php", "<?php");
    let compiled = |php: &Php| {
        let said = php.compile(0);
        assert!(said.done && said.next == 6, "{said:?}");
        said.compiled
    };
    assert_eq!(compiled(&php), 3);
    // The other one of the two comes in a request of its own, and then nothing is left to do.
    assert_eq!((compiled(&php), compiled(&php)), (1, 0));
    assert_eq!(php.look(LATER).releases["next"].files, 4);
    assert!(!Path::new(&mark).exists());
    php.run("releases/next/a.php", 0);
    assert!(Path::new(&mark).exists());
}

/// The time ends in the middle. The next question goes on there and not at the first file.
#[test]
fn compiling_says_whether_it_came_to_the_last_file() {
    let Some(php) = Php::start(&["opcache.memory_consumption=512", "memory_limit=1G"]) else {
        return;
    };
    fs::create_dir(php.path("releases/next")).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(php.path(&format!("releases/one/{name}.php")), "<?php").unwrap();
        fs::write(php.path(&format!("releases/next/{name}.php")), "<?php").unwrap();
        php.run(&format!("releases/one/{name}.php"), 0);
    }
    let large: String = (0..150_000)
        .map(|n| format!("function f{n}($a) {{ return $a + {n}; }}\n"))
        .collect();
    fs::write(php.path("releases/next/a.php"), format!("<?php {large}")).unwrap();
    let said = |compiled, next, done| Compiled { compiled, next, done };
    assert_eq!(php.compile(0), said(1, 1, false));
    assert_eq!(php.compile(1), said(2, 3, true));
    assert_eq!(php.compile(0), said(0, 3, true));
    assert_eq!(php.compile(9), said(0, 9, true));
}

#[test]
fn a_php_without_opcache_says_nothing() {
    let Some(php) = Php::start(&["opcache.enable=0"]) else {
        return;
    };
    assert_eq!(php.run("look.php", 0), "{}");
    assert_eq!(php.run("compile.php", 0), r#"{"compiled":0,"next":0,"done":true}"#);
    assert!(serde_json::from_str::<Cache>("{}").is_err());
    assert!(Path::new(LOOK_PATH).starts_with(FOLDER));
}
