//! The source: what is in the file, what is not, and that nothing of the site changes.

use std::cell::Cell;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;

use super::*;

/// Everything about the files of a site that somebody could change.
fn state(folder: &Path) -> Vec<String> {
    let mut all = Vec::new();
    let mut open = vec![folder.to_owned()];
    while let Some(path) = open.pop() {
        let about = fs::symlink_metadata(&path).unwrap();
        let held = if about.is_symlink() {
            format!("{:?}", fs::read_link(&path).unwrap())
        } else if about.is_dir() {
            open.extend(fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
            String::new()
        } else if about.is_file() {
            build::hex(Sha256::digest(fs::read(&path).unwrap()))
        } else {
            "special".into()
        };
        let times = (about.mtime_nsec(), about.ctime(), about.ctime_nsec());
        all.push(format!("{path:?} {:o} {} {times:?} {held}", about.mode(), about.ino()));
    }
    all.sort();
    all
}

fn fault(site: &Site) -> (JobProblem, String) {
    match site.pack() {
        Err(Fault::Of(problem, path)) => (problem, path.to_str().unwrap().into()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_release_arrives_as_it_was() {
    let site = Site::new();
    let long = format!("{}/{}", "d".repeat(120), "f".repeat(130));
    site.file(&long, "long");
    site.file("-rf", "an option");
    site.file("--checkpoint-action=exec=sh", "another");
    site.file("a name\nwith 'quotes' $(id)", "odd");
    site.file("bin/tool", "#!/bin/sh");
    site.mode("bin/tool", 0o755);
    fs::create_dir(site.release().join("empty")).unwrap();
    let target = format!("{}/{}", "d".repeat(120), "f".repeat(130));
    site.link("to-long", &target);
    let (bytes, packed) = site.pack().unwrap();

    let out = unpack(&bytes);
    let read = |path: &str| fs::read_to_string(out.path().join(path)).unwrap();
    for (path, text) in [
        ("artisan", "artisan"),
        (&*long, "long"),
        ("-rf", "an option"),
        ("--checkpoint-action=exec=sh", "another"),
        ("a name\nwith 'quotes' $(id)", "odd"),
        ("to-long", "long"),
        (".sokmo-built-with", "PHP 8.5.14\n"),
    ] {
        assert_eq!(read(path), text, "{path}");
    }
    let mode = |path: &str| fs::metadata(out.path().join(path)).unwrap().mode() & 0o7777;
    assert_eq!((mode("bin/tool"), mode("artisan")), (0o755, 0o644));
    assert!(out.path().join("empty").is_dir());
    let changed = |folder: &Path| fs::metadata(folder.join("artisan")).unwrap().mtime();
    assert_eq!(changed(out.path()), changed(&site.release()));
    assert_eq!(check_it(&bytes, packed), Ok(()));
}

#[test]
fn secrets_uploads_and_what_this_server_made_stay_here() {
    let site = Site::new();
    for path in [
        "bootstrap/cache/config.php",
        "bootstrap/cache/config.migrate.php",
        "bootstrap/cache/events.php",
        "bootstrap/cache/routes-v7.php",
        "bootstrap/cache/views/a.php",
        ".sokmo-not-live",
        ".sokmo-older-files",
    ] {
        site.file(path, "planted");
    }
    site.file("bootstrap/cache/packages.php", "packages");
    site.file("config/.env", "of a package");
    site.link(".env", "../../shared/.env");
    site.link("storage", "../../shared/storage");
    site.link("public/storage", "../storage/app/public");
    site.link("public/uploads", "../../../shared/uploads");
    site.link("media", site.base().join("shared/media").to_str().unwrap());
    let names = names(&site.pack().unwrap().0);
    for left in [
        ".env",
        "storage",
        "public/storage",
        "public/uploads",
        "media",
        ".sokmo-release",
        ".sokmo-not-live",
        ".sokmo-older-files",
        "bootstrap/cache/config.php",
        "bootstrap/cache/config.migrate.php",
        "bootstrap/cache/events.php",
        "bootstrap/cache/routes-v7.php",
        "bootstrap/cache/views",
        "bootstrap/cache/views/a.php",
    ] {
        assert!(!names.contains(&left.into()), "{left}");
    }
    for sent in [".sokmo-built-with", "bootstrap/cache/packages.php", "config/.env"] {
        assert!(names.contains(&sent.into()), "{sent}");
    }

    // Also when they are files and folders of the release itself.
    let site = Site::new();
    site.file(".env", "planted");
    site.file("storage/app/planted.pdf", "planted");
    let (bytes, _) = site.pack().unwrap();
    assert!(!String::from_utf8_lossy(&plain(&bytes)).contains("planted"));
}

#[test]
fn a_folder_that_the_app_ships_in_place_of_the_storage_link_is_sent() {
    let site = Site::new();
    site.file("public/storage/catalog.pdf", "shipped");
    let (bytes, packed) = site.pack().unwrap();
    assert!(names(&bytes).contains(&"public/storage/catalog.pdf".into()));
    assert_eq!(check_it(&bytes, packed), Ok(()));
}

#[test]
fn a_link_is_written_down_and_never_followed() {
    let site = Site::new();
    site.file("../../outside/secret", "planted");
    site.file("config/app.php", "app");
    let release = site.release();
    let whole = |path: &str| release.join(path).to_str().unwrap().to_owned();
    for (link, to, kept) in [
        ("plain", "config/app.php".to_owned(), "config/app.php"),
        ("config/up", "../artisan".into(), "../artisan"),
        ("gone", "config/nothing".into(), "config/nothing"),
        ("folder", "config".into(), "config"),
        ("config/whole", whole("config/app.php"), "../config/app.php"),
        ("back", format!("../{FOLDER}/artisan"), "artisan"),
        (
            "live",
            site.base().join("current/artisan").to_str().unwrap().into(),
            "artisan",
        ),
        ("itself", whole(""), "."),
        ("upload", "storage/app/x".into(), "storage/app/x"),
    ] {
        site.link(link, &to);
        let (bytes, _) = site.pack().unwrap();
        let out = unpack(&bytes);
        assert_eq!(fs::read_link(out.path().join(link)).unwrap(), Path::new(kept), "{link}");
        fs::remove_file(release.join(link)).unwrap();
    }

    for to in [
        "/etc/passwd",
        "../../outside/secret",
        "../../../../../../../../etc",
        "config/../../../outside",
        "../../other-1/artisan",
        "../../../shared-not/x",
        "../../../shared/../.env",
        // `public` can be a link, and then this is another place than it looks.
        "../public/../artisan",
    ] {
        site.link("config/leads-out", to);
        assert_eq!(
            fault(&site),
            (JobProblem::ReleaseUnsafe, "config/leads-out".into()),
            "{to}"
        );
        fs::remove_file(release.join("config/leads-out")).unwrap();
    }
}

#[test]
fn only_files_folders_and_links_are_sent_and_no_mode_opens_more() {
    let site = Site::new();
    for (path, mode) in [
        ("setuid", 0o4755),
        ("open", 0o777),
        ("closed", 0o400),
        ("sticky", 0o1644),
    ] {
        site.file(path, "x");
        site.mode(path, mode);
    }
    fs::hard_link(site.release().join("artisan"), site.release().join("twin")).unwrap();
    // A short path: the one of a socket has a limit.
    let short = tempfile::tempdir_in("/tmp").unwrap();
    let _socket = UnixListener::bind(short.path().join("s")).unwrap();
    fs::rename(short.path().join("s"), site.release().join("app.sock")).unwrap();
    let pipe = site.release().join("pipe");
    assert!(Command::new("/usr/bin/mkfifo").arg(&pipe).status().unwrap().success());
    let sparse = File::create(site.release().join("sparse")).unwrap();
    sparse.set_len(3 << 20).unwrap();
    let (bytes, packed) = site.pack().unwrap();

    let names = names(&bytes);
    assert!(!names.contains(&"app.sock".into()) && !names.contains(&"pipe".into()));
    assert_eq!(check_it(&bytes, packed), Ok(()));
    assert!(packed.unpacked >= 3 << 20 && bytes.len() < 1 << 20);
    let out = unpack(&bytes);
    let about = |path: &str| fs::metadata(out.path().join(path)).unwrap();
    for (path, mode) in [("setuid", 0o755), ("open", 0o755), ("closed", 0o600), ("sticky", 0o644)] {
        assert_eq!(about(path).mode() & 0o7777, mode, "{path}");
    }
    assert_eq!((about("twin").nlink(), about("twin").len()), (1, 7));
    assert_eq!(fs::read(out.path().join("sparse")).unwrap(), vec![0; 3 << 20]);
}

#[test]
fn the_source_is_the_same_before_and_after_and_also_after_a_cut() {
    let site = Site::new();
    site.file("large", &noise(300_000));
    site.link("storage", "../../shared/storage");
    let before = state(site.base());
    site.pack().unwrap();
    assert_eq!(state(site.base()), before);

    for after in [0, 1, 50_000] {
        let out = Hooked {
            left: after,
            hook: || Err(ErrorKind::BrokenPipe.into()),
        };
        assert_eq!(pack::pack(&site.release(), out, MOST), Err(Fault::Output));
        assert_eq!(state(site.base()), before);
    }
}

#[test]
fn a_release_that_changes_meanwhile_is_not_sent() {
    let change = |change: &dyn Fn(&Site)| {
        let site = Site::new();
        site.file("large", &noise(3_000_000));
        site.file("build/app-old.js", "old");
        site.link("latest", "build/app-old.js");
        site.link("a-link", "build/app-old.js");
        site.file("bootstrap/cache/config.php", "planted");
        let done = Cell::new(false);
        let out = Hooked {
            left: 1000,
            hook: || {
                if !done.replace(true) {
                    change(&site);
                }
                Ok(())
            },
        };
        let result = pack::pack(&site.release(), out, MOST);
        assert!(done.get());
        result
    };
    assert!(change(&|_| {}).is_ok());
    let of = |path: &str| Err(Fault::Of(JobProblem::ReleaseChanged, path.into()));
    // A deploy takes the mark away before it removes a release.
    let marked = change(&|site| fs::remove_file(site.release().join(".sokmo-release")).unwrap());
    assert_eq!(marked, of(".sokmo-release"));
    let large = |site: &Site| {
        OpenOptions::new()
            .append(true)
            .open(site.release().join("large"))
            .unwrap()
    };
    assert_eq!(change(&|site| large(site).write_all(b"more").unwrap()), of("large"));
    assert_eq!(change(&|site| large(site).set_len(2_000_000).unwrap()), of("large"));
    // The same size, and other bytes.
    let rewritten = change(&|site| site.file("large", &noise(3_000_000).replace('a', "b")));
    assert_eq!(rewritten, of("large"));
    // `public` was listed already, and comes later.
    let gone = change(&|site| fs::remove_dir_all(site.release().join("public")).unwrap());
    assert_eq!(gone, of("public"));

    // What was packed already, when `large` is read.
    let release = |site: &Site, path: &str| site.release().join(path);
    let packed: [fn(&Site); 5] = [
        |site| site.file("build/app-new.js", "new"),
        |site| site.file("artisan", "another"),
        |site| fs::remove_file(site.release().join("build/app-old.js")).unwrap(),
        |site| fs::rename(site.release().join("build"), site.release().join("built")).unwrap(),
        |site| {
            fs::remove_file(site.release().join("a-link")).unwrap();
            site.link("a-link", "artisan");
        },
    ];
    for (number, edit) in packed.into_iter().enumerate() {
        assert_eq!(change(&edit), of(""), "{number}");
    }
    // A deploy links older files into its new release, and a new setting writes the cached ones again.
    let other = change(&|site| {
        fs::hard_link(release(site, "artisan"), site.base().join("artisan")).unwrap();
        fs::write(release(site, "bootstrap/cache/config.new"), "planted").unwrap();
        fs::rename(
            release(site, "bootstrap/cache/config.new"),
            release(site, "bootstrap/cache/config.php"),
        )
        .unwrap();
    });
    assert!(other.is_ok(), "{other:?}");
}

#[test]
fn a_folder_without_its_own_mark_is_no_release() {
    for mark in [None, Some("another-1\n"), Some("")] {
        let site = Site::new();
        fs::remove_file(site.release().join(".sokmo-release")).unwrap();
        if let Some(mark) = mark {
            site.file(".sokmo-release", mark);
        }
        assert_eq!(fault(&site), (JobProblem::ReleaseChanged, ".sokmo-release".into()));
        // Known before the first byte, and not after an hour.
        let mut out = Vec::new();
        assert!(pack::pack(&site.release(), &mut out, MOST).is_err() && out.is_empty());
    }
    // A link to a right one.
    let site = Site::new();
    fs::rename(site.release().join(".sokmo-release"), site.release().join("right")).unwrap();
    site.link(".sokmo-release", "right");
    assert_eq!(fault(&site).0, JobProblem::ReleaseChanged);
}

#[test]
fn what_cannot_be_read_and_what_is_too_much_has_its_own_reason() {
    let site = Site::new();
    site.file("config/closed", "x");
    site.mode("config/closed", 0);
    assert_eq!(fault(&site), (JobProblem::ReleaseUnreadable, "config/closed".into()));
    site.mode("config/closed", 0o600);

    let (_, packed) = site.pack().unwrap();
    let with = |files, bytes| pack::pack(&site.release(), io::sink(), (files, bytes));
    assert_eq!(with(packed.files, packed.unpacked), Ok(packed));
    for (files, bytes) in [(packed.files - 1, MOST.1), (MOST.0, packed.unpacked - 1)] {
        let Err(Fault::Of(problem, _)) = with(files, bytes) else {
            panic!("{files} {bytes}");
        };
        assert_eq!(problem, JobProblem::TooLarge);
    }
}

#[test]
fn what_the_command_says_comes_back_and_nothing_else_does() {
    let ended = |code, errors: &str| Ended {
        code: Some(code),
        bytes: 0,
        errors: errors.into(),
    };
    let packed = Packed { files: 3, unpacked: 9 };
    let (code, line) = pack::say(Ok(packed));
    assert_eq!(pack::said(&ended(code, &line)), Ok(packed));
    for problem in [
        JobProblem::ReleaseChanged,
        JobProblem::ReleaseUnreadable,
        JobProblem::ReleaseUnsafe,
        JobProblem::TooLarge,
    ] {
        let (code, line) = pack::say(Err(Fault::Of(problem, "a\x1b[31m\nb".into())));
        let (said, place) = pack::said(&ended(code, &line)).unwrap_err();
        assert_eq!(said, problem);
        let place = place.unwrap();
        assert!(!place.contains(char::is_control) && place.starts_with('a'), "{place:?}");
    }
    // Words of another program are not for the panel.
    for (code, line) in [(1, "planted"), (126, "planted"), (0, "planted")] {
        assert_eq!(
            pack::said(&ended(code, line)),
            Err((JobProblem::ReleaseUnreadable, None))
        );
    }
}

#[test]
fn the_user_of_the_site_packs_and_the_arguments_say_only_where() {
    let record = record(false);
    let command = pack::command(&record.site.target().unwrap(), FOLDER);
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!(command.get_program(), "/usr/sbin/runuser");
    let folder = format!("{}/releases/{FOLDER}", record.site.target().unwrap().base_dir);
    assert_eq!(
        args,
        [
            "-u",
            &*record.user,
            "--",
            "/usr/sbin/sokmo-agent",
            "job",
            "pack",
            &folder
        ]
    );
}

/// A writer that does something after so many bytes, at each write.
struct Hooked<F> {
    left: usize,
    hook: F,
}

impl<F: FnMut() -> io::Result<()>> Write for Hooked<F> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.left < data.len() {
            self.left = 0;
            (self.hook)()?;
        } else {
            self.left -= data.len();
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Site {
    fn link(&self, path: &str, to: &str) {
        let path = self.release().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(to, path).unwrap();
    }

    fn mode(&self, path: &str, mode: u32) {
        fs::set_permissions(self.release().join(path), fs::Permissions::from_mode(mode)).unwrap();
    }
}
