//! `site try` gives a release to the live PHP, and `unit <id> refresh web` ends a deploy.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use anyhow::bail;
use sokmo_engine::Runtime;
use sokmo_engine::php::PhpVersion;
use sokmo_engine::trial::TriedPage;

use super::*;

const OLD: &str = "1111111aaaaaaa-7";
const NEW: &str = "2222222bbbbbbb-8";
/// Enough for one pause.
const SOON: Duration = Duration::from_millis(250);
const START: u64 = 1_790_000_000;
/// A note after a reload: nothing else can be in PHP.
const NONE: &str = r#"{"start":0,"releases":[],"ready":null}"#;
const POOL: &str = "/etc/systemd/system/app-1-web.conf";
const RELOADS: &str = "try-reload-or-restart app-1-web.service";

/// What the PHP of the site says. The numbers are those of a small app.
#[derive(Clone)]
struct Says {
    start: u64,
    active: u64,
    releases: Vec<&'static str>,
    more: &'static str,
}

struct Server {
    files: RefCell<BTreeMap<String, String>>,
    current: Cell<&'static str>,
    php: RefCell<Option<Says>>,
    /// What the pages answer, one after the other, and how busy PHP is after each. Then 200.
    pages: RefCell<Vec<(u16, u64)>>,
    asked: RefCell<Vec<String>>,
    /// How many files PHP compiles at each question for that, and how busy it is then. Then none.
    compiles: RefCell<Vec<(&'static str, u64)>>,
    compiled: Cell<usize>,
    /// Where the next question for that has to go on.
    from: RefCell<String>,
    /// How many more times every process is busy.
    crowd: Cell<u64>,
    /// How many more times PHP does not say how busy it is.
    silent: Cell<u64>,
    calls: RefCell<Vec<String>>,
    disk_is_full: Cell<bool>,
    reload_fails: Cell<bool>,
    /// How often PHP says its older start after a signal to reload, and how often it still will.
    late: Cell<u64>,
    reloading: Cell<Option<u64>>,
    /// The note is there, and reading it fails.
    unreadable: Cell<bool>,
    /// How busy PHP is after it said what it holds.
    after_look: Cell<Option<u64>>,
    /// How long PHP needs to say how busy it is, and what it holds.
    slow: Cell<(Duration, Duration)>,
    maps: RefCell<String>,
    dir: tempfile::TempDir,
}

impl Server {
    fn new() -> Self {
        let mut site = crate::tests::spec(1);
        site.runtime = Some(Runtime::Php);
        site.php = Some(PhpVersion::V8_5);
        let record = Record {
            user: "site_1".into(),
            uid: 1234,
            installed: BTreeMap::new(),
            coming: BTreeMap::new(),
            asleep: false,
            site,
        };
        let server = Self {
            files: RefCell::default(),
            current: Cell::new(OLD),
            php: RefCell::new(Some(Says {
                start: START,
                active: 1,
                releases: vec![OLD],
                more: "",
            })),
            pages: RefCell::default(),
            asked: RefCell::default(),
            compiles: RefCell::default(),
            compiled: Cell::new(0),
            from: RefCell::new("0".into()),
            crowd: Cell::new(0),
            calls: RefCell::default(),
            disk_is_full: Cell::new(false),
            silent: Cell::new(0),
            reload_fails: Cell::new(false),
            late: Cell::new(0),
            reloading: Cell::new(None),
            unreadable: Cell::new(false),
            after_look: Cell::new(None),
            slow: Cell::default(),
            maps: RefCell::new(
                "55-66 r-xp 0 08:01 7 /usr/sbin/php-fpm8.5\n77-88 rw-s 0 0 1 /dev/zero (deleted)\n".into(),
            ),
            dir: tempfile::tempdir().unwrap(),
        };
        record.save(&server).unwrap();
        server.set(POOL, "[app-1]\npm = static\npm.max_children = 8\n");
        server
    }

    fn set(&self, path: &str, text: &str) {
        self.files.borrow_mut().insert(path.into(), text.into());
    }

    fn says(&self, change: impl FnOnce(&mut Says)) {
        change(self.php.borrow_mut().as_mut().unwrap());
    }

    fn record(&self) -> Record {
        registry::one(self, 1).unwrap().unwrap()
    }

    fn meet(&self, tried: Tried) -> Result<()> {
        let record = self.record();
        let php = Php {
            host: self,
            record: &record,
            site: &record.site.target().unwrap(),
            give_up: Instant::now() + SOON,
        };
        php.meet((NEW, "/up"), tried)
    }

    /// Whether the release is ready before its visitors. Nothing that goes wrong for it may end the deploy.
    fn gives(&self, tried: Tried) -> bool {
        self.meet(tried).unwrap();
        self.given().is_some_and(|given| given.ready.as_deref() == Some(NEW))
    }

    /// What the log says when PHP looked and the release came to it.
    fn says_of_it(&self) -> Result<String> {
        let record = self.record();
        let php = Php {
            host: self,
            record: &record,
            site: &record.site.target().unwrap(),
            give_up: Instant::now() + SOON,
        };
        let (start, cache) = php.look()?;
        let mut note = Given {
            start,
            releases: vec![OLD.into(), NEW.into()],
            ready: None,
        };
        save(self, 1, &note)?;
        php.give(OLD, (NEW, "/up"), &mut note, &cache)
    }

    fn note(&self, text: &str) {
        self.set(&registry::given(1), text);
    }

    /// The releases that PHP can know, as the note says.
    fn known(&self) -> Vec<String> {
        self.given().unwrap().releases
    }

    /// The release is given, and then live.
    fn deployed() -> Self {
        let server = Self::new();
        assert!(server.gives(Tried::Passed));
        server.current.set(NEW);
        server.asked.borrow_mut().clear();
        server
    }

    /// Whether the end of a deploy reloads PHP.
    fn reloads(&self) -> bool {
        let reloaded = Cell::new(0);
        refresh_within(self, &self.record().site.target().unwrap(), SOON, || {
            reloaded.set(reloaded.get() + 1);
            Ok(())
        })
        .unwrap();
        assert!(reloaded.get() < 2);
        reloaded.get() == 1
    }

    fn why(&self) -> String {
        match goes_on(self, &self.record().site.target().unwrap(), Instant::now() + SOON) {
            Ok(_) => String::new(),
            Err(why) => format!("{why:#}"),
        }
    }

    fn asked(&self) -> usize {
        self.asked.borrow().len()
    }

    fn reloaded(&self) -> usize {
        self.calls.borrow().iter().filter(|call| *call == RELOADS).count()
    }

    fn given(&self) -> Option<Given> {
        given(self, 1)
    }
}

/// The last file, and nothing was new.
const NOTHING: &str = r#"{"compiled":0,"next":120,"done":true}"#;

fn answer_after(takes: Duration, limit: Duration) -> Result<()> {
    thread::sleep(takes.min(limit));
    ensure!(takes <= limit, "No answer in time");
    Ok(())
}

fn page(passed: bool) -> TriedPage {
    TriedPage {
        path: "/up".into(),
        status: Some(200),
        passed,
    }
}

fn good() -> Trial {
    Trial::Asked {
        since: 1,
        pages: vec![page(true)],
    }
}

impl Host for Server {
    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.borrow().contains_key(path))
    }
    fn config(&self, path: &str) -> Result<Option<String>> {
        ensure!(
            !self.unreadable.get() || path != registry::given(1),
            "Input/output error"
        );
        Ok(self.files.borrow().get(path).cloned())
    }
    fn config_lossy(&self, path: &str) -> Result<Option<String>> {
        self.config(path)
    }
    fn folder(&self, path: &str) -> Result<()> {
        assert_eq!(path, "/usr/lib/sokmo-php-cache");
        Ok(())
    }
    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        ensure!(!self.disk_is_full.get() || content.is_none(), "No space left on device");
        match content {
            Some(text) => self.set(path, text),
            None => drop(self.files.borrow_mut().remove(path)),
        }
        Ok(())
    }
    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.install(path, Some(std::str::from_utf8(data)?))
    }
    fn records(&self) -> Result<Vec<Record>> {
        Ok(vec![self.record()])
    }
    fn proc(&self) -> std::path::PathBuf {
        let folder = self.dir.path().join("77");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("maps"), self.maps.borrow().as_str()).unwrap();
        self.dir.path().into()
    }
    fn fpm_status(&self, socket: &str, owner: u32, limit: Duration) -> Result<String> {
        answer_after(self.slow.get().0, limit)?;
        assert_eq!((socket, owner), ("/run/app-1-web/status.sock", 1234));
        match self.reloading.get() {
            Some(0) => {
                self.reloading.set(None);
                self.says(|php| php.start += 1);
            }
            Some(times) => self.reloading.set(Some(times - 1)),
            None => {}
        }
        let php = self.php.borrow();
        if self.silent.get() > 0 {
            self.silent.set(self.silent.get() - 1);
            bail!("No answer in time");
        }
        let Says { start, mut active, .. } = *php.as_ref().context("Connection refused")?;
        if self.crowd.get() > 0 {
            self.crowd.set(self.crowd.get() - 1);
            active = 8;
        }
        Ok(format!(
            r#"{{"process manager":"static","start time":{start},"active processes":{active},"total processes":8,"max active processes":3}}"#
        ))
    }
    fn php_script(&self, socket: &str, path: &str, values: &[(&str, &str)], limit: Duration) -> Result<String> {
        assert_eq!(socket, "/run/app-1-web.sock");
        if path == cache::COMPILE_PATH {
            assert_eq!(
                values,
                [
                    ("SOKMO_BASE", "/home/site_1/app-1"),
                    ("SOKMO_LIVE", OLD),
                    ("SOKMO_NEXT", NEW),
                    ("SOKMO_FROM", self.from.borrow().as_str()),
                ]
            );
            assert_eq!(self.asked(), 3, "only a release that answers");
            self.compiled.set(self.compiled.get() + 1);
            let mut compiles = self.compiles.borrow_mut();
            if compiles.is_empty() {
                return Ok(NOTHING.into());
            }
            let (says, active) = compiles.remove(0);
            self.says(|php| php.active = active);
            // The next question goes on there, or begins again after the last file.
            let said: Option<cache::Compiled> = serde_json::from_str(says).ok();
            let from = said.filter(|said| !said.done).map_or(0, |said| said.next);
            self.from.replace(from.to_string());
            return Ok(says.into());
        }
        assert_eq!(path, cache::LOOK_PATH);
        answer_after(self.slow.get().1, limit)?;
        let now = self.php.borrow().clone();
        if let Some(active) = self.after_look.get() {
            self.says(|php| php.active = active);
        }
        let php = now;
        let php = php.as_ref().context("Connection refused")?;
        assert_eq!(
            values,
            [
                ("SOKMO_BASE", "/home/site_1/app-1"),
                ("SOKMO_SINCE", php.start.to_string().as_str()),
                (
                    "SOKMO_SETTINGS",
                    &format!("{POOL}:/etc/systemd/system/app-1-web.service")
                ),
            ]
        );
        if !php.more.is_empty() && !php.more.starts_with('"') {
            return Ok(php.more.into());
        }
        let releases: Vec<_> = php
            .releases
            .iter()
            .map(|one| format!(r#""{one}":{{"bytes":11000000,"files":452}}"#))
            .collect();
        let all = format!(
            r#"{{"full":false,"used":49000000,"free":207000000,"wasted":0,"names":2662,"most_names":32531,"releases":{{{}}},
               "through_current":0,"changed":0,"settings":0,"preloads":false,"jit":false,"apcu":false}}"#,
            releases.join(",")
        );
        // Such as `"full":true`.
        let name = php.more.split(':').next().unwrap();
        Ok(match all.find(name).filter(|_| !name.is_empty()) {
            Some(at) => {
                let end = at + all[at..].find([',', '}']).unwrap();
                format!("{}{}{}", &all[..at], php.more, &all[end..])
            }
            None => all,
        })
    }
    fn page(&self, socket: &str, owner: Option<u32>, page: &Page, limit: Duration) -> Result<u16> {
        // The visitors' own PHP, but with the folder of the release and not `current`.
        assert_eq!((socket, owner), ("/run/app-1-web.sock", None));
        assert!(limit <= PATIENCE);
        assert_eq!((page.domain, page.path), ("app1.example.com", "/up"));
        // A cut from now on must not make anybody believe that PHP never saw it.
        let given = self.given().expect("written before the first question");
        assert!(given.releases.contains(&NEW.to_owned()) && given.ready.is_none());
        self.asked.borrow_mut().push(page.release.into());
        let mut pages = self.pages.borrow_mut();
        if pages.is_empty() {
            return Ok(200);
        }
        let (status, active) = pages.remove(0);
        self.says(|php| php.active = active);
        ensure!(status > 0, "No answer in time");
        Ok(status)
    }
    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        Ok(match (program, args) {
            ("/usr/sbin/runuser", [.., "/home/site_1/app-1/current"]) => match self.current.get() {
                "" => String::new(),
                folder => format!("releases/{folder}\n"),
            },
            (SYSTEMCTL, ["show", "--property=MainPID", "--value", "app-1-web.service"]) => "77\n".into(),
            (SYSTEMCTL, ["try-reload-or-restart", _]) => {
                self.calls.borrow_mut().push(args.join(" "));
                ensure!(!self.reload_fails.get(), "Job failed.\nSee the journal.");
                self.reloading.set(Some(self.late.get()));
                String::new()
            }
            ("/usr/bin/cat", ["/proc/meminfo"]) => "MemTotal: 4000000 kB\n".into(),
            _ => bail!("unexpected {program} {args:?}"),
        })
    }
}

#[test]
fn a_tried_release_is_ready_before_its_visitors_and_php_goes_on() {
    let server = Server::new();
    assert!(server.gives(Tried::Passed));
    assert_eq!(
        *server.asked.borrow(),
        vec![format!("/home/site_1/app-1/releases/{NEW}"); 3]
    );
    let given = server.given().unwrap();
    assert_eq!((given.start, given.ready.as_deref()), (START, Some(NEW)));
    assert_eq!(given.releases, [OLD, NEW]);
    server.current.set(NEW);
    assert!(!server.reloads());
    // The next deploy keeps what PHP was given before.
    assert!(server.given().is_some());
    assert_eq!(server.reloaded(), 0);
}

#[test]
fn a_release_that_nobody_tried_is_not_asked_beside_the_visitors() {
    let asked = |pages| Trial::Asked { since: 1, pages };
    assert!(Tried::from(&asked(vec![page(true)])) == Tried::Passed);
    for trial in [
        Trial::NoMemory { free: 1, needed: 2 },
        Trial::OutOfMemory,
        Trial::NotStarted,
        Trial::Unknown,
        asked(vec![]),
        asked(vec![page(true), page(false)]),
    ] {
        assert!(Tried::from(&trial) == Tried::LeftOut, "{trial:?}");
    }
    // One that failed never goes live, so not even a PHP that knows it has to reload.
    let server = Server::new();
    server.says(|php| php.releases = vec![OLD, NEW]);
    let record = server.record();
    let site = record.site.target().unwrap();
    let failed = asked(vec![page(false)]);
    assert!(before_switch(&server, &record, &site, (NEW, "/up"), failed).is_ok());
    assert_eq!((server.asked(), server.reloaded()), (0, 0));

    let server = Server::new();
    assert!(!server.gives(Tried::LeftOut));
    server.current.set(NEW);
    assert_eq!(server.asked(), 0);
    assert!(server.reloads());
}

#[test]
fn visitors_keep_the_processes_that_they_need() {
    // How many are busy, and whether one more leaves half of them free.
    for (most, active, asks) in [
        (8, 0, true),
        (8, 3, true),
        (8, 4, false),
        (8, 8, false),
        (2, 0, true),
        (2, 1, false),
        (1, 0, false),
        (8, u64::MAX, false),
    ] {
        let server = Server::new();
        server.set(POOL, &format!("pm = ondemand\npm.max_children = {most}\n"));
        server.says(|php| php.active = active);
        server.note(NONE);
        let begun = Instant::now();
        assert_eq!(server.gives(Tried::Passed), asks, "{active} of {most}");
        // One process is never enough, so there is nothing to wait for.
        assert!(most > 1 || begun.elapsed() < PAUSE);
        assert_eq!(server.asked(), if asks { 3 } else { 0 }, "{active} of {most}");
        server.current.set(NEW);
        assert_eq!(server.reloads(), !asks);
    }
    // They all came in the same moment, and a moment later there is time.
    let server = Server::new();
    server.crowd.set(1);
    assert!(server.gives(Tried::Passed) && server.asked() == 3);
    server.current.set(NEW);
    server.crowd.set(1);
    assert!(!server.reloads());
    // They come between two questions.
    let server = Server::new();
    server.pages.replace(vec![(200, 5)]);
    assert!(format!("{:#}", server.says_of_it().unwrap_err()).contains("5 of its 8 processes"));
    assert_eq!(server.asked(), 1);
    // One question without an answer is nothing. After the second one it ends.
    for (silent, asks) in [(1, true), (2, false)] {
        let server = Server::new();
        server.note(NONE);
        server.silent.set(silent);
        assert_eq!(server.gives(Tried::Passed), asks, "{silent}");
    }
    // Or while PHP says what it holds.
    let server = Server::new();
    server.after_look.set(Some(4));
    assert!(!server.gives(Tried::Passed) && server.asked() == 0);
    // A pool that says nothing.
    let server = Server::new();
    server.note(NONE);
    server.set(POOL, "pm.max_children = many\n");
    assert!(!server.gives(Tried::Passed) && server.asked() == 0);
}

#[test]
fn a_bad_answer_ends_the_questions_and_the_deploy_goes_on_as_before() {
    for answers in [vec![(500, 1)], vec![(200, 1), (503, 1)], vec![(0, 1)], vec![(302, 1)]] {
        let server = Server::new();
        let count = answers.len();
        server.pages.replace(answers);
        // The command itself fails for nobody.
        let record = server.record();
        let site = record.site.target().unwrap();
        assert_eq!(
            before_switch(&server, &record, &site, (NEW, "/up"), good()).unwrap(),
            good()
        );
        assert_eq!(server.asked(), count);
        assert!(server.given().unwrap().ready.is_none());
        server.current.set(NEW);
        assert!(server.reloads());
        // After it, PHP knows nothing else.
        assert_eq!(
            (server.known(), server.given().unwrap().ready),
            (vec![NEW.into()], None)
        );
    }
    // Nor does a note that cannot be written. The older one must not stay.
    let server = Server::deployed();
    server.current.set(OLD);
    server.disk_is_full.set(true);
    assert!(!server.gives(Tried::Passed) && server.given().is_none());
    assert_eq!(server.asked(), 0);
}

#[test]
fn php_compiles_what_visitors_use_now_until_nothing_is_missing() {
    const SOME: &str = r#"{"compiled":90,"next":120,"done":true}"#;
    // The time was over before the last file. It says nothing new there, but that is not the end.
    const PART: &str = r#"{"compiled":90,"next":100,"done":false}"#;
    const LOOKED: &str = r#"{"compiled":0,"next":50,"done":false}"#;
    for (compiles, count, all) in [
        (vec![], 1, true),
        (vec![(SOME, 1), (SOME, 2)], 3, true),
        (vec![(LOOKED, 1), (NOTHING, 1)], 2, true),
        // Something was new, so all of it once more.
        (vec![(LOOKED, 1), (PART, 1), (NOTHING, 1)], 4, true),
        // Visitors come, or PHP says something else. What it has by then is enough for the switch.
        (vec![(SOME, 1), (SOME, 5), (SOME, 1)], 2, false),
        (vec![(LOOKED, 5)], 1, false),
        (vec![("{}", 1), (SOME, 1)], 1, false),
        (vec![(r#"{"compiled":0}"#, 1), (SOME, 1)], 1, false),
        (
            vec![(r#"{"compiled":-1,"next":1,"done":true}"#, 1), (SOME, 1)],
            1,
            false,
        ),
    ] {
        let server = Server::new();
        server.compiles.replace(compiles);
        let said = server.says_of_it().unwrap();
        assert_eq!(said.starts_with("PHP has the release, so"), all, "{said}");
        assert_eq!(server.compiled.get(), count);
        assert_eq!(server.given().unwrap().ready.as_deref(), Some(NEW));
        server.says(|php| php.active = 1);
        server.current.set(NEW);
        assert!(!server.reloads());
    }
    // A bad page ends it before.
    let server = Server::new();
    server.pages.replace(vec![(500, 1)]);
    assert!(!server.gives(Tried::Passed) && server.compiled.get() == 0);
}

#[test]
fn without_a_php_that_runs_nothing_is_asked() {
    // Nobody can say which one is live. An older answer must not count then.
    let server = Server::deployed();
    server.current.set("not a release");
    assert!(!server.gives(Tried::Passed) && server.given().is_none());
    let server = Server::new();
    server.current.set("");
    assert!(!server.gives(Tried::Passed) && server.given().is_none());
    let server = Server::new();
    server.php.replace(None);
    assert!(!server.gives(Tried::Passed) && server.asked() == 0);
}

/// The live release again: its files changed, and it is the one that visitors have.
#[test]
fn the_live_release_again_ends_with_a_reload() {
    let server = Server::deployed();
    assert!(!server.gives(Tried::Passed));
    assert_eq!((server.asked(), server.reloaded()), (0, 0));
    // The deploy was cut before its reload. So PHP still has the older one, also when it cannot say so.
    assert_eq!(server.known(), [OLD, NEW]);
    server.says(|php| php.active = 8);
    let record = server.record();
    let site = record.site.target().unwrap();
    assert!(before_switch(&server, &record, &site, (OLD, "/up"), good()).is_ok());
    assert_eq!((server.asked(), server.reloaded()), (0, 1));

    let server = Server::deployed();
    server.meet(Tried::Passed).unwrap();
    assert!(server.reloads());
    // The note could not be read at first. Its older answer must not count at the end.
    let server = Server::deployed();
    server.unreadable.set(true);
    server.meet(Tried::Passed).unwrap();
    server.unreadable.set(false);
    assert!(server.reloads());
    // Without a note, this deploy must not write one that sounds complete.
    let server = Server::new();
    server.current.set(NEW);
    server.meet(Tried::Passed).unwrap();
    assert!(server.given().is_none());
}

/// A folder that comes back after it was deleted, one of a deploy that did not go live, or a rollback.
#[test]
fn a_release_that_php_knows_already_is_forgotten_before_the_switch() {
    for tried in [Tried::Passed, Tried::LeftOut] {
        let server = Server::new();
        server.says(|php| php.releases = vec![OLD, NEW]);
        assert!(!server.gives(tried));
        assert_eq!((server.asked(), server.reloaded()), (0, 1));
        server.current.set(NEW);
        assert!(server.reloads());
    }
    // PHP does not say what it holds, but the note does. Without one nobody knows.
    let other = NONE.replace("[]", r#"["3333333ccccccc-9"]"#);
    let this = NONE.replace("[]", &format!(r#"["{NEW}"]"#));
    for (note, reloads) in [(this.as_str(), 1), (&other, 0), (NONE, 0), ("", 1), ("{", 1)] {
        let server = Server::new();
        server.note(note);
        server.says(|php| php.active = 8);
        assert!(!server.gives(Tried::LeftOut));
        assert_eq!(server.reloaded(), reloads, "{note}");
        // From now on visitors can get it, whoever tried it.
        assert!(server.known().ends_with(&[OLD.into(), NEW.into()]), "{note}");
    }
}

/// The release was given and never went live. Now it comes again with other settings, and PHP does not reload.
#[test]
fn a_release_does_not_go_live_while_php_has_older_files_of_it() {
    let server = Server::deployed();
    server.current.set(OLD);
    server.says(|php| php.releases = vec![OLD, NEW]);
    server.reload_fails.set(true);
    let error = format!("{:#}", server.meet(Tried::Passed).unwrap_err());
    assert!(error.contains("cannot go live") && !error.contains('\n'), "{error}");
    // The older answer counts no more, whoever switches now.
    assert!(server.given().unwrap().ready.is_none());
    assert_eq!(server.known(), [OLD, NEW]);
    server.current.set(NEW);
    assert!(server.why().contains("did not have the release"));

    // Nobody can say whether PHP knows it. That alone ends no deploy.
    let server = Server::new();
    server.says(|php| php.active = 8);
    server.reload_fails.set(true);
    assert!(!server.gives(Tried::Passed));
    assert_eq!((server.asked(), server.reloaded()), (0, 1));
    // And nobody can say it at the next deploy either.
    assert!(server.given().is_none());
    // Also when a note is there again that could not be read.
    let server = Server::deployed();
    server.current.set(OLD);
    server.says(|php| php.active = 8);
    server.reload_fails.set(true);
    server.unreadable.set(true);
    server.meet(Tried::Passed).unwrap();
    server.unreadable.set(false);
    assert!(server.given().is_none());
}

/// A reload is only a signal.
#[test]
fn the_switch_waits_until_php_started_again() {
    const OTHER: &str = "3333333ccccccc-9";
    let known = |late| {
        let server = Server::new();
        server.says(|php| php.releases = vec![OTHER, OLD, NEW]);
        server.late.set(late);
        let begun = Instant::now();
        server.meet(Tried::Passed).unwrap();
        (server, begun.elapsed())
    };
    let (server, _) = known(2);
    assert!(server.reloading.get().is_none());
    assert_eq!(server.known(), [OLD, NEW]);
    // It ends no deploy, but PHP can still have all of them.
    let (server, took) = known(u64::MAX);
    assert!(took > RELOAD - PAUSE && took < RELOAD * 2, "{took:?}");
    assert_eq!(server.known(), [OTHER, OLD, NEW]);
    // A site without PHP that runs does not wait.
    let server = Server::new();
    server.php.replace(None);
    let begun = Instant::now();
    server.meet(Tried::Passed).unwrap();
    assert_eq!(server.reloaded(), 1);
    assert!(begun.elapsed() < RELOAD / 2);
}

/// The trial has a memory of its own for APCu. In the PHP of the visitors the release would write into that of the live
/// one, also when nothing is in it yet.
#[test]
fn a_release_does_not_run_beside_a_live_one_that_it_shares_memory_with() {
    for more in [r#""apcu":true"#, r#""preloads":true"#] {
        let server = Server::new();
        server.says(|php| php.more = more);
        assert!(!server.gives(Tried::Passed), "{more}");
        assert_eq!((server.asked(), server.compiled.get(), server.reloaded()), (0, 0, 0));
        server.current.set(NEW);
        assert!(server.reloads(), "{more}");
    }
}

#[test]
fn a_slow_php_has_one_limit_for_all_questions() {
    let long = Duration::from_secs(1);
    let short = SOON / 5;
    for (status, look) in [(long, Duration::ZERO), (short, long), (SOON * 2 / 5, Duration::ZERO)] {
        let server = Server::new();
        server.note(NONE);
        server.slow.set((status, look));
        let begun = Instant::now();
        assert!(!server.gives(Tried::Passed));
        assert!(begun.elapsed() < SOON * 2, "{:?}", begun.elapsed());
        assert!(server.asked() < 3);
    }
}

#[test]
fn whoever_is_not_sure_reloads() {
    type Change = fn(&Server);
    let cases: [(&str, Change); 14] = [
        ("did not have the release", |server| {
            server.set(&registry::given(1), "{")
        }),
        ("did not have the release", |server| {
            server.files.borrow_mut().remove(&registry::given(1));
        }),
        // Somebody switched to another one.
        ("did not have the release", |server| server.current.set(OLD)),
        ("no release is live", |server| server.current.set("")),
        ("started again", |server| server.says(|php| php.start += 1)),
        ("does not say how busy", |server| drop(server.php.replace(None))),
        ("busy with visitors", |server| server.says(|php| php.active = 7)),
        ("checks uploads", |server| server.set(&registry::unloaded(1), "")),
        ("does not say what it holds", |server| {
            server.says(|php| php.more = "{}")
        }),
        ("does not say what it holds", |server| {
            server.says(|php| php.more = "<b>Fatal error</b>")
        }),
        ("does not say what it holds", |server| {
            server.says(|php| php.more = r#""free":-1"#)
        }),
        ("is full", |server| server.says(|php| php.more = r#""full":true"#)),
        ("settings changed", |server| {
            server.says(|php| php.more = r#""settings":1"#)
        }),
        ("an update", |server| {
            server
                .maps
                .replace("5-6 r-xp 0 08:01 7 /usr/lib/php/20250925/redis.so (deleted)\n".into());
        }),
    ];
    assert_eq!(Server::deployed().why(), "");
    for (reason, change) in cases {
        let server = Server::deployed();
        change(&server);
        assert!(server.why().contains(reason), "{reason}: {}", server.why());
        assert!(server.reloads(), "{reason}");
        assert!(server.given().is_none_or(|given| given.ready.is_none()), "{reason}");
    }
    // The clock was set back, so nobody knows which files are new.
    let server = Server::new();
    server.says(|php| php.start = 99_999_999_999);
    assert!(format!("{:#}", server.says_of_it().unwrap_err()).contains("clock"));
}

#[test]
fn a_reload_that_fails_is_still_an_error() {
    let server = Server::deployed();
    server.says(|php| php.more = r#""settings":1"#);
    let site = server.record().site.target().unwrap();
    let error = refresh(&server, &site, || bail!("PHP cannot use the file")).unwrap_err();
    assert_eq!(error.to_string(), "PHP cannot use the file");
    assert!(server.given().unwrap().ready.is_none());
    assert_eq!(server.known(), [OLD, NEW]);
}
