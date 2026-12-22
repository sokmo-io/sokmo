use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};

use crate::tests::spec;

const NOW: PhpVersion = PhpVersion::V8_4;

/// Stands in for apt, dpkg, systemd and gpg.
struct Server {
    files: RefCell<HashMap<String, String>>,
    packages: RefCell<BTreeSet<String>>,
    package_state: Cell<&'static str>,
    masked: Cell<bool>,
    own_fpm: Cell<&'static str>,
    fingerprint: Cell<&'static str>,
    units: Cell<&'static str>,
    main_pid: Cell<&'static str>,
    also_removed: Cell<&'static str>,
    /// Another program holds a lock for this many attempts.
    busy: Cell<u32>,
    /// apt commands with this word fail.
    broken: Cell<&'static str>,
    calls: RefCell<Vec<String>>,
    lock: tempfile::NamedTempFile,
}

impl Host for Server {
    fn php_lock(&self) -> PathBuf {
        self.lock.path().into()
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.borrow().contains_key(path))
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.borrow().get(path).cloned())
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        self.calls.borrow_mut().push(format!("write {path}"));
        match content {
            Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
            None => self.files.borrow_mut().remove(path),
        };
        Ok(())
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
            (SYSTEMCTL, "show") => self.main_pid.get().into(),
            (SYSTEMCTL, "reload" | "--no-block") => {
                ensure!(self.broken.get() != "reload", "no reload");
                String::new()
            }
            ("/usr/bin/dpkg-query", _) => self
                .packages
                .borrow()
                .iter()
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
            ("/usr/bin/php8.4", "-v") => "PHP 8.4.29 (cli)\n".into(),
            ("/usr/sbin/php-fpm8.4", "-v") => "PHP 8.4.29 (fpm-fcgi)\n".into(),
            _ => bail!("unexpected {call}"),
        })
    }

    fn packages(&self, program: &str, args: &[&str]) -> Result<(bool, String)> {
        let call = format!("{program} {}", args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        if self.busy.get() > 0 {
            self.busy.set(self.busy.get() - 1);
            return Ok((
                false,
                "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 7 (unattended-upgr)".into(),
            ));
        }
        if !self.broken.get().is_empty() && args.contains(&self.broken.get()) {
            return Ok((false, "E: planted-secret".into()));
        }
        let named = args.iter().filter(|arg| arg.starts_with("php8.4-"));
        if args.contains(&"install") && !args.contains(&"--download-only") && !args.contains(&"--fix-broken") {
            assert!(self.masked.get(), "FPM would start");
            self.packages.borrow_mut().extend(named.map(|name| name.to_string()));
            self.packages.borrow_mut().insert("php8.4-common".into());
            if args.contains(&"acl") {
                self.files.borrow_mut().insert(SETFACL.into(), String::new());
            }
        } else if args.contains(&"remove") {
            self.packages.borrow_mut().clear();
        }
        Ok((true, String::new()))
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
                masked: Cell::new(false),
                own_fpm: Cell::new("inactive\n"),
                fingerprint: Cell::new(FINGERPRINT),
                units: Cell::new(""),
                main_pid: Cell::new("0"),
                also_removed: Cell::new(""),
                busy: Cell::new(0),
                broken: Cell::new(""),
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
        [
            r#"Unattended-Upgrade::Origins-Pattern { "origin=deb.sury.org,codename=${distro_codename}"; };"#,
            r#"DPkg::Post-Invoke { "if [ -x /usr/sbin/sokmo-agent ]; then /usr/bin/systemd-run --quiet --no-block --collect /usr/sbin/sokmo-agent php refresh </dev/null >/dev/null 2>&1 || true; fi"; };"#,
        ]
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
    let ready = || fixture.php().status(&[]).unwrap().versions[1].ready;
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
fn deleted_files_show_that_a_process_is_old() {
    let read = |files: &[&str]| {
        let maps: String = files
            .iter()
            .map(|file| format!("7f-7f r-xp 0 fc:01 1  {file}\n"))
            .collect();
        Process::read(1, &maps).map(|process| (process.version, process.stale))
    };
    let fpm = "/usr/sbin/php-fpm8.4";
    assert_eq!(read(&["/usr/bin/caddy", "/usr/lib/php/20240924/redis.so"]), None);
    assert_eq!(read(&["/home/shop/shop/current/php8.4"]), None);
    assert_eq!(read(&["/usr/lib/apache2/modules/libphp8.4.so"]), Some((NOW, false)));
    // OPcache's shared memory, and a file of the app.
    let memory = [
        "/dev/zero (deleted)",
        "/tmp/.ZendSem.x (deleted)",
        "/home/shop/x.so (deleted)",
    ];
    assert_eq!(read(&[&[fpm], &memory[..]].concat()), Some((NOW, false)));
    assert_eq!(read(&["/usr/sbin/php-fpm8.4 (deleted)"]), Some((NOW, true)));
    for old in [
        "/usr/lib/php/20240924/mbstring.so (deleted)",
        "/usr/lib/x86_64-linux-gnu/libpcre2-8.so.0.15.0 (deleted)",
    ] {
        assert_eq!(read(&[fpm, old]), Some((NOW, true)), "{old}");
    }
}

#[test]
fn a_refresh_reloads_sites_and_restarts_workers_and_nothing_else() {
    let old = &["/usr/sbin/php-fpm8.4 (deleted)"][..];
    let slice = "sokmo.slice/sokmo-sites.slice";
    for (unit, main, expected) in [
        ("shop-web.service", "50", Some("reload shop-web.service")),
        (
            "shop-worker@2.service",
            "50",
            Some("--no-block restart shop-worker@2.service"),
        ),
        ("shop-scheduler.service", "50", None),
        // Only an old child is left, or a site in another language started PHP.
        ("shop-web.service", "51", None),
    ] {
        let fixture = Fixture::new();
        fixture.server.main_pid.set(main);
        fixture.process(50, &format!("{slice}/{unit}"), old);
        fixture.php().refresh().unwrap();
        let calls: Vec<_> = fixture
            .calls()
            .into_iter()
            .filter(|call| !call.contains(" show "))
            .collect();
        let expected: Vec<_> = expected.iter().map(|call| format!("{SYSTEMCTL} {call}")).collect();
        assert_eq!(calls, expected, "{unit} {main}");
    }

    let fixture = Fixture::new();
    fixture.process(50, &format!("{slice}/shop-web.service"), &["/usr/sbin/php-fpm8.4"]);
    fixture.process(51, "system.slice/php-daemon.service", old);
    fixture.process(52, "user.slice/session-1.scope", old);
    fixture.php().refresh().unwrap();
    assert!(fixture.calls().is_empty());

    fixture.process(50, &format!("{slice}/shop-web.service"), old);
    fixture.server.main_pid.set("50\n");
    fixture.server.broken.set("reload");
    assert!(fixture.php().refresh().is_err());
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
    });
    fixture
        .server
        .units
        .set("/etc/systemd/system/app-2-worker@.service\n/etc/systemd/system/other.service\n");
    let status = fixture.php().status(&records).unwrap();
    assert_eq!(
        status.versions.iter().find(|php| php.version == NOW).unwrap(),
        &InstalledPhp {
            version: NOW,
            release: Some("8.4.29".into()),
            ready: false,
            sites: vec![2],
            in_use: true,
        }
    );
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
    for args in [&["install", "8.4"][..], &["remove", "8.4"], &["status", "8.4"], &[]] {
        assert_eq!(execute(args, b"").unwrap_err().to_string(), "Unknown operation");
    }
    assert_eq!(execute(&["status"], b"x").unwrap_err().to_string(), "Unexpected input");
}

#[test]
fn a_refresh_goes_on_when_nothing_holds_the_lock_of_dpkg() {
    wait_for_dpkg("/nonexistent/lock").unwrap();
    let file = tempfile::NamedTempFile::new().unwrap();
    wait_for_dpkg(file.path().to_str().unwrap()).unwrap();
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
    fixture.php().reserve(NOW).unwrap();
    fixture.server.files.borrow_mut().remove(SETFACL);
    assert!(fixture.php().reserve(NOW).is_err());
}
