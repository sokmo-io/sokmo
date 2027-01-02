use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use anyhow::{Context, bail};
use sokmo_engine::Runtime;

use super::*;
use crate::listen::Hear;

const V: PhpVersion = PhpVersion::V8_5;

/// What another package brings along.
const NEEDS: [(&str, &str); 1] = [("php8.5-memcached", "php8.5-msgpack")];

/// Stands in for apt, dpkg and Debian's module tools, with PHP 8.5.
struct Server {
    files: RefCell<BTreeMap<String, String>>,
    links: RefCell<BTreeMap<String, BTreeMap<String, String>>>,
    installed: RefCell<BTreeSet<String>>,
    /// The ini files that every site reads.
    on: RefCell<BTreeSet<String>>,
    /// The packages of the source, and those that only show after the lists were read again.
    source: Cell<&'static [&'static str]>,
    later: Cell<&'static [&'static str]>,
    /// These cannot be installed.
    broken: Cell<&'static str>,
    dismod_works: Cell<bool>,
    also_removed: Cell<&'static str>,
    records: RefCell<Vec<Record>>,
    calls: RefCell<Vec<String>>,
    kill_at: Cell<usize>,
    dir: tempfile::TempDir,
}

impl Server {
    fn new() -> Self {
        let server = Self {
            files: RefCell::default(),
            links: RefCell::default(),
            installed: RefCell::new(["php8.5-fpm", "php8.5-cli", "php8.5-redis"].map(String::from).into()),
            on: RefCell::new(BTreeSet::from(["redis".to_owned()])),
            source: Cell::new(&[
                "php8.5-fpm",
                "php8.5-imagick",
                "php8.5-memcached",
                "php8.5-msgpack",
                "php8.5-soap",
                "php8.5-sybase",
                "php8.6-imagick",
            ]),
            later: Cell::new(&[]),
            broken: Cell::new(""),
            dismod_works: Cell::new(true),
            also_removed: Cell::new(""),
            records: RefCell::default(),
            calls: RefCell::default(),
            kill_at: Cell::new(usize::MAX),
            dir: tempfile::tempdir().unwrap(),
        };
        for module in ["imagick", "memcached", "msgpack", "soap", "pdo_dblib"] {
            let ini = format!("; priority=25\nextension={module}.so\n");
            server
                .files
                .borrow_mut()
                .insert(format!("/etc/php/8.5/mods-available/{module}.ini"), ini);
        }
        server
    }

    fn step(&self, call: String) -> Result<()> {
        let mut calls = self.calls.borrow_mut();
        ensure!(calls.len() + 1 < self.kill_at.get(), "killed");
        calls.push(call);
        Ok(())
    }

    fn called(&self, text: &str) -> usize {
        self.calls.borrow().iter().filter(|call| call.contains(text)).count()
    }

    fn php(&self) -> Php<'_, Self> {
        Php::new(self, Duration::ZERO)
    }

    /// What was missing, and why it failed.
    fn add(&self, names: &[&str]) -> (Vec<String>, Option<JobProblem>) {
        let mut missing = Vec::new();
        let wanted = PhpExtensions::of(names.iter().copied()).unwrap();
        let result = self.php().add_extensions(V, wanted, &mut missing);
        (missing, result.err().map(|error| error.downcast().unwrap()))
    }

    /// The only site has these extensions.
    fn site(&self, names: &[&str]) -> SiteTarget {
        let mut spec = crate::tests::spec(1);
        spec.runtime = Some(Runtime::Php);
        spec.php = Some(V);
        spec.php_extensions = PhpExtensions::of(names.iter().copied()).unwrap();
        let site = spec.target().unwrap();
        self.records.replace(vec![Record {
            site: spec,
            user: "site_1".into(),
            uid: 1234,
            installed: BTreeMap::new(),
            coming: BTreeMap::new(),
            asleep: false,
        }]);
        site
    }

    fn a_minute_later(&self) {
        look_after(self, Duration::from_secs(1_000_000)).unwrap();
    }

    fn state(&self) -> Option<BTreeMap<String, bool>> {
        let files = self.files.borrow();
        let state: State = serde_json::from_str(files.get(STATE)?).unwrap();
        Some(state.packages)
    }

    fn has(&self, name: &str) -> bool {
        self.installed.borrow().contains(&format!("php8.5-{name}"))
    }

    /// Those of `names` that apt would add, with what they need.
    fn plan(&self, names: &[&str]) -> Option<Vec<String>> {
        let mut plan = Vec::new();
        for name in names {
            if !self.source.get().contains(name) || *name == self.broken.get() {
                return None;
            }
            let needs = NEEDS
                .iter()
                .filter(|(package, _)| package == name)
                .map(|(_, needs)| needs);
            plan.extend(needs.chain([name]).map(|name| name.to_string()));
        }
        plan.retain(|name| !self.installed.borrow().contains(name));
        Some(plan)
    }
}

fn php_names<'a>(args: &[&'a str]) -> Vec<&'a str> {
    args.iter().copied().filter(|arg| arg.starts_with("php8.")).collect()
}

impl Host for Server {
    fn lock_dir(&self) -> PathBuf {
        self.dir.path().into()
    }
    fn records(&self) -> Result<Vec<Record>> {
        Ok(self.records.borrow().clone())
    }
    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.borrow().contains_key(path))
    }
    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.borrow().get(path).cloned())
    }
    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        self.step(format!("write {path}"))?;
        match content {
            Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
            None => self.files.borrow_mut().remove(path),
        };
        Ok(())
    }
    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.install(path, Some(std::str::from_utf8(data)?))
    }
    fn names(&self, folder: &str) -> Result<Vec<String>> {
        if folder.starts_with("/etc/php/") {
            let on = self.on.borrow();
            let all = on.iter().map(|module| format!("20-{module}.ini"));
            return Ok(all.filter(|_| folder.contains("/8.5/")).collect());
        }
        let start = format!("{folder}/");
        let links = self.links.borrow();
        let below = links.keys().filter_map(|path| path.strip_prefix(&start));
        Ok(below.map(|rest| rest.split('/').next().unwrap().to_owned()).collect())
    }
    fn link(&self, folder: &str, links: &BTreeMap<String, String>) -> Result<()> {
        match links.is_empty() {
            true => self.links.borrow_mut().remove(folder),
            false => self.links.borrow_mut().insert(folder.into(), links.clone()),
        };
        Ok(())
    }
    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        if [SYSTEMCTL, PHPDISMOD].contains(&program) {
            self.step(format!("{program} {}", args.join(" ")))?;
        }
        Ok(match (program, args[0]) {
            (APT_CACHE, "pkgnames") => {
                let installed = self.installed.borrow();
                let all = self
                    .source
                    .get()
                    .iter()
                    .copied()
                    .chain(installed.iter().map(String::as_str));
                all.map(|name| format!("{name}\n")).collect()
            }
            ("/usr/bin/dpkg-query", _) if args.len() == 3 => "php-common\tok\n".into(),
            ("/usr/bin/dpkg-query", _) => self
                .installed
                .borrow()
                .iter()
                .filter(|name| name.starts_with(args[3].trim_end_matches('*')))
                .map(|name| format!("{name} installed 1\n"))
                .collect(),
            (APT_GET, "-s") if args.contains(&"install") => {
                let plan = self.plan(&php_names(args)).context("E: Unable to locate package")?;
                let plan = plan.iter().map(|name| format!("Inst {name} (1 Debian:x [amd64])\n"));
                "Inst libmagickwand-6.q16-7t64 (8 Ubuntu)\n".to_owned() + &plan.collect::<String>()
            }
            (APT_GET, "-s") => {
                let mut plan: String = php_names(args)
                    .iter()
                    .map(|name| format!("Remv {name} [1]\n"))
                    .collect();
                for (package, _) in NEEDS.iter().filter(|(_, needs)| args.contains(needs)) {
                    if self.installed.borrow().contains(*package) {
                        plan += &format!("Remv {package} [1]\n");
                    }
                }
                plan + self.also_removed.get()
            }
            (PHPDISMOD, _) => {
                assert_eq!(args[..4], ["-v", "8.5", "-s", "ALL"]);
                if self.dismod_works.get() {
                    self.on
                        .borrow_mut()
                        .retain(|module| !args[4..].contains(&module.as_str()));
                }
                String::new()
            }
            (SYSTEMCTL, "start" | "stop") => {
                assert_eq!(args[1], TIMER_NAME);
                String::new()
            }
            ("/usr/bin/env", _) => {
                let folder = args[0].strip_prefix("PHP_INI_SCAN_DIR=:").unwrap();
                let links = self.links.borrow();
                let own = links.get(folder).into_iter().flat_map(|links| links.keys());
                own.filter_map(|name| Some(name.split_once('-')?.1.strip_suffix(".ini")?.to_owned() + "\n"))
                    .collect()
            }
            _ => bail!("unexpected {program} {args:?}"),
        })
    }
    fn packages(&self, program: &str, args: &[&str], _: Hear) -> Result<(bool, String)> {
        self.step(format!("{program} {}", args.join(" ")))?;
        if args.contains(&"--configure") || args.contains(&"--fix-broken") {
        } else if args.contains(&"update") {
            if !self.later.get().is_empty() {
                self.source.set(self.later.get());
            }
        } else if args.contains(&"install") {
            assert!(args.contains(&"--no-remove"));
            let Some(plan) = self.plan(&php_names(args)) else {
                return Ok((false, "E: broken".into()));
            };
            if !args.contains(&"--download-only") {
                for name in plan {
                    let modules = Extension::of_package(&name, V).unwrap().modules;
                    self.on
                        .borrow_mut()
                        .extend(modules.iter().map(|module| module.to_string()));
                    self.installed.borrow_mut().insert(name);
                }
            }
        } else if args.contains(&"remove") {
            for name in php_names(args) {
                assert!(self.installed.borrow_mut().remove(name));
            }
        } else {
            bail!("unexpected {args:?}");
        }
        Ok((true, String::new()))
    }
}

#[test]
fn a_new_package_is_written_down_first_and_turned_off_for_every_site() {
    let server = Server::new();
    assert_eq!(server.add(&["sybase", "memcached", "msgpack"]), (vec![], None));
    // Its own modules, not its name.
    assert_eq!(*server.on.borrow(), BTreeSet::from(["redis".to_owned()]));
    assert_eq!(server.called("phpdismod -v 8.5 -s ALL pdo_dblib"), 1);
    let ours = ["memcached", "msgpack", "sybase"].map(|name| (format!("php8.5-{name}"), true));
    assert_eq!(server.state().unwrap(), ours.into());
    let calls = server.calls.borrow().clone();
    let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
    let last_write = calls
        .iter()
        .take(at("--download-only"))
        .rposition(|call| call.contains(STATE));
    assert!(last_write.is_some() && at("start sokmo-php-extensions.timer") < at("--download-only"));
    drop(calls);

    // Again, it does nothing with packages.
    server.calls.take();
    assert_eq!(server.add(&["memcached", "msgpack"]), (vec![], None));
    assert_eq!(
        server.called("apt-get") + server.called("dpkg") + server.called("phpdismod"),
        0
    );
    // A site without any needs nothing at all.
    server.calls.take();
    assert_eq!(server.add(&[]), (vec![], None));
    assert!(server.calls.borrow().is_empty());
}

#[test]
fn what_a_person_installed_or_turned_on_is_left_alone() {
    let server = Server::new();
    server.installed.borrow_mut().insert("php8.5-imagick".into());
    server.on.borrow_mut().insert("imagick".into());
    assert_eq!(server.add(&["imagick"]), (vec![], None));
    let site = server.site(&["imagick", "soap"]);
    assert_eq!(server.add(&["imagick", "soap"]), (vec![], None));
    assert_eq!(server.state().unwrap().into_keys().collect::<Vec<_>>(), ["php8.5-soap"]);
    link(&server, &site, PhpExtensions::none()).unwrap();
    let folder = site.php_ini_folder().unwrap();
    assert_eq!(
        server.links.borrow()[&folder].keys().collect::<Vec<_>>(),
        ["25-soap.ini"]
    );

    // Somebody turns one of ours on for the whole server: then it is theirs to turn off.
    server.on.borrow_mut().insert("soap".into());
    server.site(&[]);
    server.a_minute_later();
    assert!(server.has("imagick") && server.has("soap") && server.on.borrow().contains("soap"));
    server.on.borrow_mut().remove("soap");
    server.a_minute_later();
    assert!(server.has("imagick") && !server.has("soap") && server.on.borrow().contains("imagick"));
    assert_eq!(server.state(), None);
}

#[test]
fn a_package_goes_with_the_last_site_that_uses_it() {
    let server = Server::new();
    server.add(&["memcached", "msgpack", "soap"]);
    server.site(&["memcached", "msgpack", "soap"]);
    server.a_minute_later();
    server.site(&["msgpack"]);
    server.a_minute_later();
    assert!(!server.has("memcached") && !server.has("soap") && server.has("msgpack"));
    assert_eq!(server.called("systemctl stop"), 0);
    let removal = server
        .calls
        .borrow()
        .iter()
        .rfind(|call| call.contains(" remove "))
        .cloned();
    assert!(removal.unwrap().contains("APT::Get::AutomaticRemove=false"));

    // The site itself goes. Then nothing is left to look after.
    server.records.take();
    server.a_minute_later();
    assert!(!server.has("msgpack") && server.has("redis"));
    assert_eq!(
        (server.state(), server.called("stop sokmo-php-extensions.timer")),
        (None, 1)
    );
}

#[test]
fn a_package_that_another_one_needs_now_stays_for_good() {
    let server = Server::new();
    server.add(&["soap", "imagick"]);
    server.also_removed.set("Remv acme-tools [1]\n");
    server.a_minute_later();
    assert!(server.has("soap") && server.has("imagick"));
    assert_eq!(server.called(" remove "), 0);
    assert_eq!(server.state(), None);
}

#[test]
fn one_that_cannot_be_installed_is_named_before_anything_changes() {
    let unavailable = |version, names: &[&str]| {
        let wanted = PhpExtensions::of(names.iter().copied()).unwrap();
        unavailable(&Server::new(), version, wanted).unwrap()
    };
    assert_eq!(unavailable(PhpVersion::V8_6, &["imagick", "soap"]), ["soap"]);
    assert!(unavailable(V, &["imagick", "soap"]).is_empty() && unavailable(V, &[]).is_empty());

    let server = Server::new();
    server.broken.set("php8.5-soap");
    let failed = Some(JobProblem::ExtensionsUnavailable);
    assert_eq!(server.add(&["imagick", "soap"]), (vec!["soap".into()], failed));
    assert!(!server.has("imagick") && server.called("--download-only") == 0);

    // It is in the source, but the lists are old.
    let server = Server::new();
    server.later.set(&["php8.5-gmp"]);
    assert_eq!(server.add(&["gmp"]), (vec![], None));
    assert!(server.has("gmp"));
}

#[test]
fn a_package_is_renewed_over_itself_and_stays_off_for_the_other_sites() {
    let renew = |server: &Server, names: &[&str]| {
        server.calls.take();
        let mut missing = Vec::new();
        let wanted = PhpExtensions::of(names.iter().copied()).unwrap();
        let result = server.php().renew_extensions(V, wanted, &mut missing);
        (missing, result.err().map(|error| error.downcast().unwrap()))
    };
    let server = Server::new();
    server.add(&["soap"]);
    assert_eq!(renew(&server, &["soap"]), (vec![], None));
    let calls = server.calls.borrow().clone();
    let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
    assert!(at(" update") < at("--download-only") && at("--download-only") < at("phpdismod"));
    let real = calls.iter().rfind(|call| call.contains(" install ")).unwrap();
    for part in [
        "--no-remove",
        "--reinstall",
        "Dpkg::Options::=--force-confmiss",
        "php8.5-soap",
    ] {
        assert!(real.contains(part), "{part} in {real}");
    }
    assert!(server.state().unwrap()["php8.5-soap"]);
    // One that a person turned on for every site stays on, and one that a person installed stays theirs.
    server.on.borrow_mut().insert("soap".into());
    server.installed.borrow_mut().insert("php8.5-imagick".into());
    assert_eq!(renew(&server, &["soap", "imagick"]), (vec![], None));
    assert!(server.on.borrow().contains("soap"));
    assert_eq!((server.called("phpdismod"), server.state().unwrap().len()), (0, 1));
    // The source has it no more.
    server.broken.set("php8.5-soap");
    let failed = Some(JobProblem::ExtensionsUnavailable);
    assert_eq!(renew(&server, &["soap"]), (vec!["soap".into()], failed));
    assert_eq!(server.called("--download-only"), 0);
    // A site that has it stays its user while PHP does not load it.
    let site = server.site(&["soap"]);
    server.records.borrow_mut()[0].site.php_extensions_held = site.php_extensions;
    server.on.borrow_mut().remove("soap");
    server.a_minute_later();
    assert!(server.has("soap") && server.links.borrow().is_empty());
}

#[test]
fn an_extension_that_stays_on_for_every_site_is_a_failure() {
    let server = Server::new();
    server.dismod_works.set(false);
    assert_eq!(server.add(&["soap"]), (vec![], Some(JobProblem::PackagesFailed)));
    // The next minute tries again, and then removes it.
    server.dismod_works.set(true);
    server.a_minute_later();
    assert!(!server.has("soap") && !server.on.borrow().contains("soap"));
}

#[test]
fn a_job_that_is_killed_at_any_moment_leaves_nothing_behind_for_long() {
    let last = {
        let server = Server::new();
        server.add(&["memcached", "msgpack"]);
        server.calls.borrow().len()
    };
    assert!(last > 8, "{last}");
    for moment in 1..=last + 1 {
        let server = Server::new();
        server.kill_at.set(moment);
        let wanted = PhpExtensions::of(["memcached", "msgpack"]).unwrap();
        let _ = server.php().add_extensions(V, wanted, &mut Vec::new());
        server.kill_at.set(usize::MAX);
        server.a_minute_later();
        assert_eq!(*server.on.borrow(), BTreeSet::from(["redis".to_owned()]), "{moment}");
        assert!(
            !server.has("memcached") && !server.has("msgpack") && server.has("redis"),
            "{moment}"
        );
        assert!(server.state().is_none(), "{moment}");
    }
}

#[test]
fn folders_are_repaired_and_old_ones_go() {
    let server = Server::new();
    server.add(&["soap"]);
    let old = server.site(&["imagick"]);
    link(&server, &old, PhpExtensions::none()).unwrap();
    let site = server.site(&["soap"]);
    server.a_minute_later();
    let folder = site.php_ini_folder().unwrap();
    assert_eq!(server.links.borrow().keys().collect::<Vec<_>>(), [&folder]);
    let target = "/etc/php/8.5/mods-available/soap.ini";
    assert_eq!(server.links.borrow()[&folder]["25-soap.ini"], target);
    // During a change that was cut off, both are there.
    let marker = r#"{"php":"8.5","extensions":{"on":["imagick"]}}"#;
    server
        .files
        .borrow_mut()
        .insert(crate::registry::changing(1), marker.into());
    server.a_minute_later();
    assert_eq!(server.links.borrow().len(), 2);
    assert!(server.has("soap"));
}

#[test]
fn a_status_says_what_there_is_and_what_does_not_load() {
    let server = Server::new();
    server.files.borrow_mut().insert(SOURCE_PATH.into(), String::new());
    server.add(&["imagick", "soap"]);
    server.on.borrow_mut().insert("soap".into());
    let site = server.site(&["imagick", "sybase"]);
    link(&server, &site, PhpExtensions::none()).unwrap();
    // Its ini file is there and leads nowhere.
    let folder = site.php_ini_folder().unwrap();
    server
        .links
        .borrow_mut()
        .get_mut(&folder)
        .unwrap()
        .remove("25-pdo_dblib.ini");

    let installed = BTreeMap::from([(V, server.installed.borrow().iter().cloned().collect())]);
    let versions = server.php().version_extensions(&installed).unwrap();
    assert_eq!(versions.len(), PhpVersion::ALL.len());
    let of = |version| versions.iter().find(|one| one.version == version).unwrap();
    assert_eq!(of(V).installed, ["imagick", "soap"]);
    assert_eq!(of(V).available, ["imagick", "sybase", "memcached", "msgpack", "soap"]);
    assert_eq!(of(V).everywhere, ["soap"]);
    assert_eq!(
        (&of(PhpVersion::V8_6).installed[..], &of(PhpVersion::V8_6).available[..]),
        (&[][..], &["imagick".to_owned()][..])
    );
    let sites = server.php().site_extensions(&server.records().unwrap()).unwrap();
    assert_eq!((sites.len(), sites[0].site, sites[0].until), (1, 1, None));
    assert_eq!(
        (sites[0].on, &sites[0].failing[..]),
        (site.php_extensions, &["sybase".to_owned()][..])
    );
    assert!(server.php().site_extensions(&[]).unwrap().is_empty());
    // Without the source, nothing can be installed yet.
    server.files.borrow_mut().remove(SOURCE_PATH);
    assert!(server.php().version_extensions(&installed).unwrap().is_empty());
}

#[test]
fn the_priority_is_the_one_of_debian() {
    for (ini, expected) in [
        ("; priority=25\nextension=a.so", 25),
        ("; configuration\n;priority = 35 \n", 35),
        ("extension=a.so\n", 20),
        ("; priority=high\n", 20),
    ] {
        assert_eq!(priority(ini), expected, "{ini}");
    }
}
