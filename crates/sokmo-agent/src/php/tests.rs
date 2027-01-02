use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};

use sokmo_engine::php::jobs;

use crate::kept_answers::keep;
use crate::tests::spec;

mod purge;
mod repair;

const NOW: PhpVersion = PhpVersion::V8_4;

/// Stands in for apt, dpkg, systemd and gpg.
struct Server {
    files: RefCell<HashMap<String, String>>,
    packages: RefCell<BTreeSet<String>>,
    package_state: Cell<&'static str>,
    flags: Cell<&'static str>,
    masked: Cell<bool>,
    own_fpm: Cell<&'static str>,
    fingerprint: Cell<&'static str>,
    units: Cell<&'static str>,
    also_removed: Cell<&'static str>,
    /// Another program holds a lock for this many attempts.
    busy: Cell<u32>,
    /// apt commands with this word and writes to this path fail.
    broken: Cell<&'static str>,
    /// Every program with the name `php`, and the one somebody chose by hand.
    programs: RefCell<BTreeSet<String>>,
    by_hand: Cell<Option<&'static str>>,
    calls: RefCell<Vec<String>>,
    lock: tempfile::NamedTempFile,
}

impl Host for Server {
    fn records(&self) -> Result<Vec<crate::registry::Record>> {
        self.entries()?.into_iter().map(|(_, record)| record).collect()
    }

    fn entries(&self) -> Result<Vec<(String, Result<crate::registry::Record>)>> {
        crate::tests::three_entries(self)
    }

    fn php_lock(&self) -> PathBuf {
        self.lock.path().into()
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.borrow().contains_key(path))
    }

    fn check_directory(&self, path: &str) -> Result<()> {
        ensure!(path == "/var/lib/sokmo", "Unknown directory");
        ensure!(path != self.broken.get(), "Unsafe directory {path}");
        Ok(())
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.borrow().get(path).cloned())
    }

    fn config_start(&self, path: &str, most: u64) -> Result<Option<String>> {
        let files = self.files.borrow();
        let Some(text) = files.get(path) else { return Ok(None) };
        ensure!(text != "unreadable", "Cannot read the file");
        Ok(Some(text.chars().take(most as usize).collect()))
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        ensure!(path != self.broken.get(), "Cannot write {path}");
        self.calls.borrow_mut().push(format!("write {path}"));
        match content {
            Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
            None => self.files.borrow_mut().remove(path),
        };
        Ok(())
    }

    fn install_script(&self, path: &str, content: &str) -> Result<()> {
        self.install(path, Some(content))
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        let call = format!("{program} {}", args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        Ok(match (program, args[0]) {
            ("/usr/bin/gpg", _) => {
                assert_eq!(input, KEY.as_bytes());
                format!(
                    "pub:-:3072:1:B1:1:2::-:\nfpr:::::::::{}:\nsub:-:3072:1:B2:1:2::\nfpr:::::::::45BE:\n",
                    self.fingerprint.get()
                )
            }
            ("/usr/bin/apt-cache", "policy") => {
                ensure!(
                    self.broken.get() != "policy",
                    "Conflicting values set for option Signed-By"
                );
                String::new()
            }
            (SYSTEMCTL, "is-active") => self.own_fpm.get().into(),
            (SYSTEMCTL, "is-enabled") => if self.masked.get() { "masked\n" } else { "enabled\n" }.into(),
            (SYSTEMCTL, "mask" | "unmask") => {
                self.masked.set(args[0] == "mask");
                String::new()
            }
            ("/usr/bin/dpkg-query", _) if args.len() == 3 => {
                assert_eq!(
                    args,
                    ["-W", "-f", "${binary:Package}\t${db:Status-Want}\t${db:Status-Eflag}\n"]
                );
                self.flags.get().into()
            }
            ("/usr/bin/dpkg-query", _) => self
                .packages
                .borrow()
                .iter()
                .filter(|name| name.starts_with(args[3].trim_end_matches('*')))
                .map(|name| format!("{name} {} 8.4.29-1+debsuryorg24.04.1+1\n", self.package_state.get()))
                .chain(["php8.4-xdebug config-files 3.5.0-1\n".into()])
                .collect(),
            ("/usr/bin/grep", _) => self.units.get().into(),
            (APT_GET, "-s") => {
                let mut plan = String::from("Reading package lists...\n");
                for name in self.packages.borrow().iter() {
                    plan += &format!("Remv {name} [8.4.29-1]\n");
                }
                plan + self.also_removed.get()
            }
            (ALTERNATIVES, "--query") => self.alternatives(),
            (ALTERNATIVES, "--install") => {
                assert_eq!(args[1..], ["/usr/bin/php", "php", TERMINAL_PATH, "1000"]);
                assert!(self.files.borrow().contains_key(TERMINAL_PATH));
                self.programs.borrow_mut().insert(TERMINAL_PATH.into());
                String::new()
            }
            (ALTERNATIVES, "--remove") => {
                assert!(self.programs.borrow_mut().remove(args[2]));
                String::new()
            }
            ("/usr/bin/readlink", _) => match args[1] {
                "/usr/bin/php" => self.answers().unwrap_or_default() + "\n",
                path => format!("{path}\n"),
            },
            ("/usr/sbin/php-fpm8.4", "-i") => {
                "memory_limit => 128M => 128M\nmax_execution_time => 30 => 30\ndate.timezone => UTC => UTC\n".into()
            }
            ("/usr/bin/php8.4", "-i") => {
                "memory_limit => -1 => -1\nmax_execution_time => 0 => 0\ndate.timezone => UTC => UTC\n".into()
            }
            ("/usr/bin/php8.4", "-v") => "PHP 8.4.29 (cli)\n".into(),
            ("/usr/sbin/php-fpm8.4", "-v") => "PHP 8.4.29 (fpm-fcgi)\n".into(),
            _ => bail!("unexpected {call}"),
        })
    }

    fn packages(&self, program: &str, args: &[&str], hear: Hear) -> Result<(bool, String)> {
        let call = format!("{program} {}", args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        hear(Some("Reading package lists..."));
        if self.busy.get() > 0 {
            self.busy.set(self.busy.get() - 1);
            // What apt 2.8 and 3.2 and dpkg say, each in turn.
            let words = [
                "E: Could not get lock /var/cache/apt/archives/lock. It is held by process 7 (apt-get)",
                "E: Unable to acquire the dpkg frontend lock (/var/lib/dpkg/lock-frontend), is another process using it?",
                "E: Unable to lock the administration directory (/var/lib/dpkg/), is another process using it?",
                "dpkg: error: dpkg frontend lock was locked by another process with pid 7",
            ];
            let words = words[self.busy.get() as usize % words.len()];
            hear(Some(words));
            return Ok((false, words.into()));
        }
        if !self.broken.get().is_empty() && args.contains(&self.broken.get()) {
            return Ok((false, "E: planted-secret".into()));
        }
        if args.contains(&"--reinstall") {
            if self.broken.get() != "unavailable" {
                self.flags.set("libc6:amd64\tinstall\tok\n");
            }
            return Ok((true, String::new()));
        }
        let named = args.iter().filter(|arg| arg.starts_with("php8.4-"));
        if args.contains(&"install") && !args.contains(&"--download-only") && !args.contains(&"--fix-broken") {
            assert!(self.masked.get(), "FPM would start");
            for name in named {
                hear(Some(&format!("Setting up {name} (8.4.29-1) ...")));
                self.packages.borrow_mut().insert(name.to_string());
            }
            self.packages.borrow_mut().insert("php8.4-common".into());
            self.programs.borrow_mut().insert("/usr/bin/php8.4".into());
            if args.contains(&"acl") {
                self.files.borrow_mut().insert(SETFACL.into(), String::new());
            }
        } else if args.contains(&"remove") {
            self.packages.borrow_mut().clear();
            self.programs.borrow_mut().remove("/usr/bin/php8.4");
        }
        Ok((true, String::new()))
    }
}

impl Server {
    /// What `php` leads to: the choice of a person, else the highest priority.
    fn answers(&self) -> Option<String> {
        if let Some(path) = self.by_hand.get() {
            return Some(path.into());
        }
        let programs = self.programs.borrow();
        let ours = programs.get(TERMINAL_PATH);
        ours.or(programs.iter().next_back()).cloned()
    }

    fn alternatives(&self) -> String {
        let Some(now) = self.answers() else {
            return String::new();
        };
        let mut text = format!("Name: php\nLink: /usr/bin/php\nStatus: auto\nBest: {now}\nValue: {now}\n");
        for path in self.programs.borrow().iter() {
            text += &format!("\nAlternative: {path}\nPriority: 1\n");
        }
        text
    }

    fn choice(&self) -> Option<String> {
        self.files.borrow().get(CHOICE_PATH).cloned()
    }
}

struct Fixture {
    server: Server,
    proc: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let release = "ID=ubuntu\nVERSION_CODENAME=noble\n";
        Self {
            server: Server {
                files: RefCell::new([("/usr/lib/os-release".into(), release.into())].into()),
                packages: RefCell::default(),
                package_state: Cell::new("installed"),
                flags: Cell::new("libc6:amd64\tinstall\tok\n"),
                masked: Cell::new(false),
                own_fpm: Cell::new("inactive\n"),
                fingerprint: Cell::new(FINGERPRINT),
                units: Cell::new(""),
                also_removed: Cell::new(""),
                busy: Cell::new(0),
                broken: Cell::new(""),
                programs: RefCell::default(),
                by_hand: Cell::new(None),
                calls: RefCell::default(),
                lock: tempfile::NamedTempFile::new().unwrap(),
            },
            proc: tempfile::tempdir().unwrap(),
        }
    }

    fn php(&self) -> Php<'_, Server> {
        Php {
            host: &self.server,
            proc: self.proc.path().into(),
            give_up: Instant::now() + Duration::from_secs(60),
            pause: Duration::ZERO,
            hear: &|_| {},
        }
    }

    fn process(&self, pid: u32, unit: &str, files: &[&str]) {
        let dir = self.proc.path().join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let maps: String = files
            .iter()
            .map(|file| format!("7f1c2a000000-7f1c2a200000 r-xp 00000000 fc:01 1234      {file}\n"))
            .collect();
        fs::write(dir.join("maps"), maps).unwrap();
        fs::write(dir.join("cgroup"), format!("0::/{unit}\n")).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        self.server.calls.take()
    }

    fn files(&self) -> usize {
        let files = self.server.files.borrow();
        files
            .keys()
            .filter(|path| path.starts_with("/etc/apt/") || *path == KEY_PATH)
            .count()
    }
}

fn reason(result: Result<()>) -> JobProblem {
    result.unwrap_err().downcast().expect("a reason from the fixed list")
}

#[test]
fn the_files_are_exactly_these() {
    let [key, pin, source, apt] = source_files("resolute");
    assert_eq!(key, ("/usr/share/keyrings/sokmo-php.asc", KEY.into()));
    assert!(KEY.starts_with("-----BEGIN PGP PUBLIC KEY BLOCK-----\n"));
    assert_eq!(
        pin,
        (
            "/etc/apt/preferences.d/sokmo-php",
            "Package: php8.* php-common libpcre2-*\nPin: origin packages.sury.org\nPin-Priority: 600\n\n\
             Package: *\nPin: origin packages.sury.org\nPin-Priority: -1\n"
                .into()
        )
    );
    assert_eq!(
        source,
        (
            "/etc/apt/sources.list.d/sokmo-php.sources",
            "# Managed by the sokmo-agent package.\nTypes: deb\nURIs: https://packages.sury.org/php/\n\
             Suites: resolute\nComponents: main\nSigned-By: /usr/share/keyrings/sokmo-php.asc\n"
                .into()
        )
    );
    assert_eq!(apt.0, "/etc/apt/apt.conf.d/54sokmo-php");
    let lines: Vec<_> = apt.1.lines().collect();
    assert_eq!(
        lines[1..],
        [r#"Unattended-Upgrade::Origins-Pattern { "origin=deb.sury.org,codename=${distro_codename}"; };"#,]
    );
}

#[test]
fn an_install_masks_fpm_first_and_a_second_one_changes_nothing() {
    let fixture = Fixture::new();
    fixture.php().install(NOW).unwrap();
    let calls = fixture.calls();
    let at = |text: &str| calls.iter().position(|call| call.contains(text)).expect(text);
    assert!(at("gpg") < at("write /usr/share/keyrings/"));
    assert!(at("write /etc/apt/preferences.d/") < at("write /etc/apt/sources.list.d/"));
    assert!(at("sourceparts=- ") < at("systemctl mask php8.4-fpm.service"));
    assert!(at("mask php8.4") < at("--download-only"));
    let install = calls.iter().rfind(|call| call.contains(" install ")).unwrap();
    assert!(
        install.contains("--no-remove") && install.contains(" php8.4-fpm ") && !install.contains("--download-only")
    );
    assert_eq!(fixture.files(), 4);

    fixture.php().install(NOW).unwrap();
    let again = fixture.calls();
    assert!(
        !again
            .iter()
            .any(|call| call.contains("write ") || call.contains("apt-get") || call.contains(" mask ")),
        "{again:?}"
    );
}

#[test]
fn nothing_is_written_when_the_key_differs() {
    let fixture = Fixture::new();
    fixture
        .server
        .fingerprint
        .set("8597670E85292A56A2DAFC9F4B466E8DF9B596A7");
    assert_eq!(reason(fixture.php().install(NOW)), JobProblem::WrongKey);
    let calls = fixture.calls();
    assert!(
        !calls
            .iter()
            .any(|call| call.contains("write ") || call.contains("apt") || call.contains(" mask ")),
        "{calls:?}"
    );
    assert_eq!(fixture.files(), 0);
}

#[test]
fn a_source_apt_cannot_read_is_taken_away_again() {
    for broken in ["policy", "update"] {
        let fixture = Fixture::new();
        fixture.server.broken.set(broken);
        assert_eq!(
            reason(fixture.php().install(NOW)),
            JobProblem::PackageSource,
            "{broken}"
        );
        assert_eq!(fixture.files(), 0, "{broken}");
        assert!(!fixture.server.masked.get());

        fixture.server.broken.set("");
        fixture.php().install(NOW).unwrap();
    }
}

#[test]
fn a_failed_install_can_run_again_and_says_nothing_of_apts_words() {
    let fixture = Fixture::new();
    fixture.server.broken.set("--download-only");
    let error = fixture.php().install(NOW).unwrap_err();
    assert!(!format!("{error:?}").contains("planted"));
    assert_eq!(reason(Err(error)), JobProblem::PackagesFailed);
    fixture.server.broken.set("");
    fixture.php().install(NOW).unwrap();
    // It first finishes what an interrupted run left.
    let calls = fixture.calls();
    assert!(calls.iter().any(|call| call.ends_with("--configure -a")));
    assert!(calls.iter().any(|call| call.ends_with("--fix-broken --no-remove")));
}

#[test]
fn packages_an_interrupted_run_left_halfway_are_not_ready() {
    let fixture = Fixture::new();
    fixture.php().install(NOW).unwrap();
    let ready = || fixture.php().status(&[]).unwrap().versions[0].ready;
    assert!(ready());
    fixture.server.package_state.set("half-configured");
    assert!(!ready());
    fixture.calls();
    assert!(fixture.php().install(NOW).is_err());
    assert!(fixture.calls().iter().any(|call| call.ends_with("--configure -a")));
}

#[test]
fn an_install_waits_for_another_program_and_then_gives_up_clearly() {
    let fixture = Fixture::new();
    fixture.server.busy.set(5);
    fixture.php().install(NOW).unwrap();

    let fixture = Fixture::new();
    fixture.server.busy.set(u32::MAX);
    let php = Php {
        give_up: Instant::now(),
        ..fixture.php()
    };
    assert_eq!(reason(php.install(NOW)), JobProblem::PackagesBusy);
    assert_eq!(fixture.files(), 0);
}

#[test]
fn a_person_hears_each_package_and_what_it_waits_for() {
    let fixture = Fixture::new();
    fixture.server.busy.set(4);
    let heard = RefCell::new(Vec::new());
    let hear = |line: Option<&str>| heard.borrow_mut().extend(line.map(String::from));
    fixture.php().heard_by(&hear).install(NOW).unwrap();
    let heard = heard.into_inner();
    let waiting = "Waiting: another program installs packages on this server";
    assert_eq!(heard[..4], [waiting; 4]);
    assert_eq!(heard.len(), 4 + NOW.packages().len());
    assert!(heard.contains(&"Setting up php8.4-cli (8.4.29-1) ...".to_owned()));
}

#[test]
fn a_running_service_of_the_package_is_left_alone() {
    let fixture = Fixture::new();
    fixture.server.own_fpm.set("active\n");
    assert_eq!(reason(fixture.php().install(NOW)), JobProblem::PhpInUse);
    assert!(!fixture.server.masked.get());
    assert_eq!(fixture.files(), 0);
}

#[test]
fn only_app_servers_with_a_known_ubuntu_can_have_php() {
    let fixture = Fixture::new();
    supported(&fixture.server).unwrap();
    let set = |path: &str, text: &str| fixture.server.files.borrow_mut().insert(path.into(), text.into());
    set("/usr/lib/os-release", "VERSION_CODENAME=jammy\n");
    assert!(supported(&fixture.server).is_err());
    set("/usr/lib/os-release", "VERSION_CODENAME=resolute\n");
    supported(&fixture.server).unwrap();
    set("/var/lib/sokmo/role.json", "\"database\"");
    assert!(supported(&fixture.server).is_err());
}

#[test]
fn a_used_version_is_not_removed() {
    let fixture = Fixture::new();
    fixture.php().install(NOW).unwrap();
    fixture.calls();

    fixture.server.units.set("/etc/systemd/system/app-1-web.service\n");
    assert_eq!(reason(fixture.php().remove(NOW)), JobProblem::PhpInUse);
    fixture.server.units.set("");
    fixture.process(40, "user.slice/session-1.scope", &["/usr/bin/php8.4 (deleted)"]);
    assert_eq!(reason(fixture.php().remove(NOW)), JobProblem::PhpInUse);
    assert!(!fixture.calls().iter().any(|call| call.contains("apt-get")));

    fixture.process(40, "user.slice/session-1.scope", &["/usr/bin/php8.5"]);
    for other in [
        "Remv php (2:8.4)\n",
        "Remv webmail [1.6]\n",
        "Inst apache2 (2.4)\n",
        "Purg php8.4 [8.4]\n",
    ] {
        fixture.server.also_removed.set(other);
        assert_eq!(reason(fixture.php().remove(NOW)), JobProblem::OtherPackages, "{other}");
    }
    assert!(fixture.server.masked.get() && !fixture.server.packages.borrow().is_empty());

    fixture.server.also_removed.set("");
    fixture.php().remove(NOW).unwrap();
    assert!(!fixture.server.masked.get() && fixture.server.packages.borrow().is_empty());
    let remove = fixture
        .calls()
        .into_iter()
        .rfind(|call| call.contains(" remove "))
        .unwrap();
    assert!(
        remove.contains(" php8.4-common ") && !remove.contains("xdebug"),
        "{remove}"
    );
    fixture.php().remove(NOW).unwrap();
}

#[test]
fn a_process_uses_a_version_also_after_its_files_were_replaced() {
    let read = |file: &str| running(&format!("7f-7f r-xp 0 fc:01 1  {file}\n"));
    for file in [
        "/usr/sbin/php-fpm8.4",
        "/usr/bin/php8.4 (deleted)",
        "/usr/lib/apache2/modules/libphp8.4.so",
    ] {
        assert_eq!(read(file), Some(NOW), "{file}");
    }
    assert_eq!(read("/usr/lib/php/20240924/redis.so"), None);
    assert_eq!(read("/home/shop/shop/current/php8.4"), None);
}

#[test]
fn a_status_names_the_sites_whose_units_run_a_version() {
    let fixture = Fixture::new();
    fixture.server.packages.replace(["php8.4-common".to_owned()].into());
    let records = [1, 2].map(|id| Record {
        site: spec(id),
        user: format!("site_{id}"),
        uid: 1000,
        installed: Default::default(),
        coming: Default::default(),
        asleep: false,
    });
    fixture
        .server
        .units
        .set("/etc/systemd/system/app-2-worker@.service\n/etc/systemd/system/other.service\n");
    let status = fixture.php().status(&records).unwrap();
    keep("php-status", &status);
    assert_eq!(
        status.versions.iter().find(|php| php.version == NOW).unwrap(),
        &InstalledPhp {
            version: NOW,
            release: Some("8.4.29".into()),
            ready: false,
            sites: vec![2],
            in_use: true,
            differences: None,
        }
    );
}

#[test]
fn an_installed_version_never_changes_what_php_is() {
    // Ubuntu's own 8.3 was there first.
    let fixture = Fixture::new();
    fixture.server.programs.borrow_mut().insert("/usr/bin/php8.3".into());
    fixture.php().install(NOW).unwrap();
    assert_eq!(fixture.server.choice().as_deref(), Some("8.3\n"));
    assert_eq!(fixture.server.answers().as_deref(), Some(TERMINAL_PATH));

    // Without any, the first one it is.
    let fixture = Fixture::new();
    fixture.php().install(NOW).unwrap();
    assert_eq!(fixture.server.choice().as_deref(), Some("8.4\n"));
    fixture.calls();
    fixture.server.programs.borrow_mut().insert("/usr/bin/php8.6".into());
    configure(&fixture.server).unwrap();
    assert_eq!(fixture.server.choice().as_deref(), Some("8.4\n"));
    assert!(
        !fixture
            .calls()
            .iter()
            .any(|call| call.contains("write ") || call.contains("--install"))
    );

    // A choice that got lost comes from what is installed.
    fixture.server.files.borrow_mut().remove(CHOICE_PATH);
    configure(&fixture.server).unwrap();
    assert_eq!(fixture.server.choice().as_deref(), Some("8.6\n"));
}

#[test]
fn a_php_that_someone_put_there_is_left_alone() {
    for path in ["/usr/bin/php7.4", "/opt/php/bin/php"] {
        let fixture = Fixture::new();
        fixture.server.by_hand.set(Some(path));
        fixture.server.programs.borrow_mut().insert(path.into());
        fixture.php().install(NOW).unwrap();
        assert!(
            !fixture
                .calls()
                .iter()
                .any(|call| call.contains("--install") || call.contains("sokmo-php "))
        );
        assert_eq!(fixture.server.choice(), None, "{path}");
        fixture
            .server
            .files
            .borrow_mut()
            .insert("/usr/bin/php".into(), String::new());
        assert_eq!(fixture.php().status(&[]).unwrap().other_php.as_deref(), Some(path));
    }
    // It comes first in PATH.
    let fixture = Fixture::new();
    fixture.php().install(NOW).unwrap();
    let mut files = fixture.server.files.borrow_mut();
    files.insert("/usr/bin/php".into(), String::new());
    drop(files);
    assert_eq!(fixture.php().status(&[]).unwrap().other_php, None);
    fixture
        .server
        .files
        .borrow_mut()
        .insert("/usr/local/bin/php".into(), String::new());
    let status = fixture.php().status(&[]).unwrap();
    assert_eq!(status.other_php.as_deref(), Some("/usr/local/bin/php"));
}

#[test]
fn the_chosen_version_stays_until_another_one_is_chosen() {
    let fixture = Fixture::new();
    assert!(fixture.php().choose(NOW).is_err());
    assert_eq!(fixture.server.choice(), None);
    fixture.php().install(NOW).unwrap();
    assert!(fixture.php().choose(PhpVersion::V8_5).is_err(), "It is not installed");

    fixture.server.packages.borrow_mut().insert("php8.5-cli".into());
    fixture.calls();
    assert_eq!(reason(fixture.php().remove(NOW)), JobProblem::PhpInTerminal);
    assert!(!fixture.calls().iter().any(|call| call.contains("apt-get")));

    fixture
        .server
        .files
        .borrow_mut()
        .insert(CHOICE_PATH.into(), "8.5\n".into());
    fixture.php().choose(NOW).unwrap();
    assert_eq!(fixture.server.choice().as_deref(), Some("8.4\n"));

    // With the last version nothing is left to choose, and nothing answers to `php`.
    fixture.server.packages.borrow_mut().remove("php8.5-cli");
    fixture.php().remove(NOW).unwrap();
    assert_eq!(fixture.server.choice(), None);
    assert!(fixture.server.programs.borrow().is_empty());
    assert!(!fixture.server.files.borrow().contains_key(TERMINAL_PATH));
}

#[test]
fn a_status_has_the_terminal_and_where_it_differs_from_the_web() {
    let fixture = Fixture::new();
    fixture.php().install(NOW).unwrap();
    let status = fixture.php().status(&[]).unwrap();
    assert_eq!((status.terminal, status.suggested), (Some(NOW), Some(NOW)));
    let differences = status
        .versions
        .iter()
        .find(|php| php.version == NOW)
        .unwrap()
        .differences
        .clone();
    let found: Vec<_> = differences
        .unwrap()
        .into_iter()
        .map(|it| format!("{} {} {}", it.setting, it.web, it.terminal))
        .collect();
    assert_eq!(found, ["memory_limit 128M -1", "max_execution_time 30 0"]);

    // The status has one answer for all sites of a version.
    let pool = include_str!("../../../../ops/templates/site-php-web.conf");
    assert!(COMPARED.iter().all(|name| !pool.contains(name)));
}

#[test]
fn a_purge_takes_php_away_again() {
    let postrm = include_str!("../../debian/postrm");
    assert!(postrm.contains(&format!("update-alternatives --remove php {TERMINAL_PATH}")));
    assert!(postrm.contains(&format!("rm -f {TERMINAL_PATH} {CHOICE_PATH}\n")));
    let scripts = format!("{} {}", cache::LOOK_PATH, cache::COMPILE_PATH);
    for files in [jobs::FILE, &scripts] {
        let (folder, _) = files.split(' ').next().unwrap().rsplit_once('/').unwrap();
        assert!(postrm.contains(&format!("rm -f {files}\n    if [ -d {folder} ]; then rmdir ")));
    }
    assert!(TERMINAL.contains(&format!("read -r sokmo_version <{CHOICE_PATH}\n")));
}

/// The program itself, with folders of the test in place of the server's.
#[test]
fn php_is_the_version_of_the_site_whose_folder_this_is() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let at = |path: &str| root.join(path);
    for folder in [
        "home/acme/shop/releases/1/public",
        "home/acme/blog",
        "home/acme/notes",
        "home/eve/shop",
        "units",
        "bin",
    ] {
        fs::create_dir_all(at(folder)).unwrap();
    }
    std::os::unix::fs::symlink("releases/1", at("home/acme/shop/current")).unwrap();
    std::os::unix::fs::symlink(at("home/acme/shop/current"), at("home/acme/notes/link")).unwrap();
    let home = at("home").display().to_string();
    let unit = |name: &str, start: &str| {
        let text = format!(
            "# WorkingDirectory=/elsewhere\n[Service]\nWorkingDirectory={home}/acme/{name}\nExecStart=/usr/sbin/{start}\n"
        );
        fs::write(at(&format!("units/{name}-web.service")), text).unwrap();
    };
    unit("shop", "php-fpm8.3 --nodaemonize");
    unit("blog", "app");
    for version in PhpVersion::ALL {
        let path = at(&format!("bin/php{version}"));
        host::replace(
            &path,
            format!("#!/bin/sh\necho {version} \"$@\" $version$name\nexit 7\n").as_bytes(),
            0o755,
        )
        .unwrap();
    }
    let program = TERMINAL
        .replace("/etc/systemd/system", at("units").to_str().unwrap())
        .replace("/home/", &format!("{home}/"))
        .replace("/usr/bin/", &format!("{}/", at("bin").display()))
        .replace(CHOICE_PATH, at("choice").to_str().unwrap());
    let run = |folder: &str| {
        let mut command = std::process::Command::new("/bin/sh");
        let output = command
            .args(["-c", &program, "php", "a b", "*"])
            .env_clear()
            .env("PWD", "/etc")
            .envs([("version", "v"), ("name", "n")])
            .current_dir(at(folder))
            .output()
            .unwrap();
        (output.status.code().unwrap(), String::from_utf8(output.stdout).unwrap())
    };
    assert_eq!(run("units"), (127, String::new()), "nothing is chosen");
    fs::write(at("choice"), "8.5\n").unwrap();
    let site = (7, "8.3 a b * vn\n".to_owned());
    let server = (7, "8.5 a b * vn\n".to_owned());
    for folder in [
        "home/acme/shop",
        "home/acme/shop/current",
        "home/acme/shop/releases/1/public",
        "home/acme/notes/link",
    ] {
        assert_eq!(run(folder), site, "{folder}");
    }
    // Not PHP, no site, another user's folder of the same name, and outside.
    for folder in [
        "home/acme/blog",
        "home/acme/notes",
        "home/eve/shop",
        "home/acme",
        "home",
        "units",
    ] {
        assert_eq!(run(folder), server, "{folder}");
    }
    unit("shop", "php-fpm8.6 --nodaemonize");
    assert_eq!(run("home/acme/shop").1, "8.6 a b * vn\n");

    // The site's own extensions, and never those of another site or from before a change.
    let folders = format!("{}.d", at("choice").display());
    let own = format!(":{folders}/shop/8.6-1");
    let start = format!("Environment=PHP_INI_SCAN_DIR={own}\nExecStart=/usr/sbin/php-fpm8.6 --nodaemonize");
    let unit = at("units/shop-web.service");
    let text = fs::read_to_string(&unit).unwrap();
    fs::write(
        &unit,
        text.replace("ExecStart=/usr/sbin/php-fpm8.6 --nodaemonize", &start),
    )
    .unwrap();
    for version in ["8.5", "8.6"] {
        let path = at(&format!("bin/php{version}"));
        host::replace(&path, b"#!/bin/sh\necho \"${PHP_INI_SCAN_DIR-none}\"\n", 0o755).unwrap();
    }
    let reads = |folder: &str, before: Option<&str>| {
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args(["-c", &program, "php"])
            .env_clear()
            .current_dir(at(folder));
        command.envs(before.map(|value| ("PHP_INI_SCAN_DIR", value)));
        let output = command.output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim_end().to_owned()
    };
    let old = format!(":{folders}/shop/8.6-2");
    // What a worker or the scheduler starts keeps the limit for one job, with the folder of this site.
    let jobs = format!(":{}", jobs::FOLDER);
    let [own_jobs, old_jobs] = [&own, &old].map(|folder| format!("{folder}{jobs}"));
    for (folder, before, expected) in [
        ("home/acme/shop/current", None, own.as_str()),
        ("home/acme/shop", Some(old.as_str()), &own),
        ("home/acme/shop", Some("/opt/acme"), "/opt/acme"),
        ("home/acme/shop", Some(""), ""),
        ("home/acme/blog", None, "none"),
        ("units", Some(old.as_str()), "none"),
        ("home/acme/shop", Some(&old_jobs), &own_jobs),
        ("home/acme/shop", Some(&jobs), &own_jobs),
        ("units", Some(&old_jobs), &jobs),
        ("units", Some(&jobs), &jobs),
    ] {
        assert_eq!(reads(folder, before), expected, "{folder} {before:?}");
    }

    // Never another version than the site's.
    fs::remove_file(at("bin/php8.6")).unwrap();
    assert_eq!(run("home/acme/shop"), (127, String::new()));
    for bad in ["", "8.5.1", "../8.5", "8.5 -r x"] {
        fs::write(at("choice"), format!("{bad}\n")).unwrap();
        assert_eq!(run("units"), (127, String::new()), "{bad}");
    }
}

#[test]
fn a_new_agent_renews_only_a_source_that_is_there() {
    let fixture = Fixture::new();
    configure(&fixture.server).unwrap();
    assert!(fixture.calls().is_empty());

    let set = |path: &str, text: &str| fixture.server.files.borrow_mut().insert(path.into(), text.into());
    set(SOURCE_PATH, "old");
    set(KEY_PATH, "old key");
    configure(&fixture.server).unwrap();
    assert_eq!(fixture.files(), 4);
    assert_eq!(fixture.server.config(KEY_PATH).unwrap().as_deref(), Some(KEY));
    assert!(!fixture.calls().iter().any(|call| call.contains("apt-get")));
}

#[test]
fn only_these_commands_exist_and_none_takes_input() {
    for args in [
        &["install", "8.4"][..],
        &["remove", "8.4"],
        &["status", "8.4"],
        &["terminal"],
        &[],
    ] {
        assert_eq!(execute(args, b"").unwrap_err().to_string(), "Unknown operation");
    }
    assert_eq!(execute(&["status"], b"x").unwrap_err().to_string(), "Unexpected input");
    let error = execute(&["terminal", "../8.4"], b"").unwrap_err();
    assert_eq!(error.to_string(), sokmo_engine::php::UnknownPhpVersion.to_string());
}

#[test]
fn an_unreadable_dpkg_lock_stops_a_refresh() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let lock = file.path().join("lock");
    let error = while_dpkg_works(lock, Duration::ZERO, || Ok(())).unwrap_err();
    assert!(error.to_string().contains("dpkg"), "{error}");
}

#[test]
fn an_unreadable_dpkg_lock_is_not_free() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let error = dpkg_is_busy(file.path().join("lock")).unwrap_err();
    assert!(error.to_string().contains("dpkg"), "{error}");
}

#[test]
fn a_missing_or_free_dpkg_lock_is_not_busy() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("lock");
    assert!(!dpkg_is_busy(&lock).unwrap());
    File::create(&lock).unwrap();
    assert!(!dpkg_is_busy(&lock).unwrap());
}

#[test]
fn a_refresh_goes_on_when_nothing_holds_the_lock_of_dpkg() {
    let works = |lock: &Path| while_dpkg_works(lock, Duration::ZERO, || Ok(())).unwrap();
    assert!(works("/nonexistent/lock".as_ref()));
    let file = tempfile::NamedTempFile::new().unwrap();
    assert!(works(file.path()));
}

#[test]
fn a_removal_waits_for_a_site_that_is_being_applied_and_then_sees_it() {
    let fixture = Fixture::new();
    assert!(fixture.php().reserve(NOW).is_err());
    fixture.php().install(NOW).unwrap();
    let applying = fixture.php().reserve(NOW).unwrap();
    assert!(host::try_lock(fixture.server.php_lock()).unwrap().is_none());
    fixture.server.units.set("/var/lib/sokmo/sites/7.json\n");
    drop(applying);
    assert_eq!(reason(fixture.php().remove(NOW)), JobProblem::PhpInUse);
    // The lock is free again after a refusal.
    drop(fixture.php().reserve(NOW).unwrap());
    fixture.server.files.borrow_mut().remove(SETFACL);
    assert!(fixture.php().reserve(NOW).is_err());
}

#[test]
fn damaged_neighbour_cannot_make_a_php_version_look_unused() -> Result<()> {
    let fixture = Fixture::new();
    let host = &fixture.server;
    crate::tests::three_records(host)?;
    host.packages.replace(["php8.4-common".to_owned()].into());
    host.units
        .set("/var/lib/sokmo/sites/1.json\n/var/lib/sokmo/sites/2.json\n/var/lib/sokmo/sites/3.json\n");
    host.install(&registry::arrival_path(2), Some("{"))?;
    let status = fixture.php().inventory()?;
    assert_eq!(status.versions[0].sites, [1, 2, 3]);
    assert!(status.versions[0].in_use);
    assert!(serde_json::to_string(&status)?.contains("2.arrival"));
    keep("php-status.damaged", &status);
    // A file edited by hand need not contain the exact text the unit search looks for.
    host.units.set("");
    let status = fixture.php().inventory()?;
    assert!(status.versions[0].in_use);
    assert_eq!(status.versions[0].sites, [1, 2, 3]);
    host.install(&registry::path(2), Some("test-content"))?;
    let error = fixture.php().inventory().unwrap_err().to_string();
    assert!(error.contains("site 2") && error.contains("2.json") && !error.contains("test-content"));
    Ok(())
}
