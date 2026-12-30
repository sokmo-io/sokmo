use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use sokmo_engine::updates::{UpdatesState, WaitingKind};

use super::*;
use crate::kept_answers::keep;
use crate::listen::Hear;
use crate::registry::Record;
use crate::tests::spec;

const SLICE: &str = "sokmo.slice/sokmo-sites.slice";
const NOTHING: &str = "0 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n";
const ONE: &str = "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.
Inst php8.4-cli [8.4.28-1+debsuryorg24.04.1+1] (8.4.29-1+debsuryorg24.04.1+1 noble [amd64])\n";
const DOWN: &str = "E: Failed to fetch https://packages.sury.org/php/dists/noble/InRelease  Could not connect\n";

const LOCKED: &str = "E: Could not get lock /var/lib/apt/lists/lock. It is held by process 7 (apt-get)";

struct Server {
    files: RefCell<HashMap<String, String>>,
    /// What `--print-uris` says about a file with sources.
    uris: RefCell<HashMap<&'static str, String>>,
    /// The answer of `apt-get update` for a file. The others work.
    broken: RefCell<HashMap<&'static str, (bool, &'static str)>>,
    lists: PathBuf,
    plan: Cell<&'static str>,
    respecting_holds: Cell<Option<&'static str>>,
    holds: Cell<&'static str>,
    installed: Cell<&'static str>,
    mains: Cell<&'static str>,
    /// The state of the units, and since when.
    states: RefCell<String>,
    /// Happens during the next reload or restart.
    meanwhile: RefCell<Option<Box<dyn FnOnce()>>>,
    reject: Cell<&'static str>,
    calls: RefCell<Vec<String>>,
    /// The files that are no text.
    data: RefCell<Vec<String>>,
}

impl Server {
    fn source(args: &[&str]) -> String {
        let file = args
            .iter()
            .find_map(|arg| arg.strip_prefix("Dir::Etc::sourcelist="))
            .unwrap();
        file.rsplit('/').next().unwrap().into()
    }
}

impl Host for Server {
    fn records(&self) -> Result<Vec<crate::registry::Record>> {
        self.entries()?.into_iter().map(|(_, record)| record).collect()
    }

    fn entries(&self) -> Result<Vec<(String, Result<crate::registry::Record>)>> {
        crate::tests::three_entries(self)
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(path == "/usr/bin/unattended-upgrade" || self.files.borrow().contains_key(path))
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.borrow().get(path).cloned())
    }

    fn config_lossy(&self, path: &str) -> Result<Option<String>> {
        self.config(path)
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        match content {
            Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
            None => self.files.borrow_mut().remove(path),
        };
        Ok(())
    }

    fn install_data(&self, path: &str, _: &[u8]) -> Result<()> {
        self.data.borrow_mut().push(path.into());
        Ok(())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.install(path, Some(std::str::from_utf8(data)?))
    }

    fn short(&self, program: &str, args: &[&str], _: u64) -> Result<String> {
        self.exec(program, args)
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        let call = format!("{program} {}", args.join(" "));
        self.calls.borrow_mut().push(call.clone());
        ensure!(
            self.reject.get().is_empty() || !call.contains(self.reject.get()),
            "rejected {call}"
        );
        Ok(match program {
            php::APT_GET if args.contains(&"--print-uris") => self
                .uris
                .borrow()
                .get(Self::source(args).as_str())
                .cloned()
                .unwrap_or_default(),
            php::APT_GET => {
                assert!(args.contains(&"-s") && args.contains(&"upgrade"));
                // apt 3 keeps held packages back unless the older solver plans.
                let held = !self.holds.get().trim().is_empty();
                assert_eq!(args.contains(&"APT::Solver=internal"), held);
                match self.respecting_holds.get() {
                    Some(plan) if held && !args.contains(&"--ignore-hold") => plan.into(),
                    _ => self.plan.get().into(),
                }
            }
            "/usr/bin/dpkg-query" => self.installed.get().into(),
            "/usr/bin/gpg" => "pub:-:3072:1:B188E2B695BD4743:1552904095:1833274803::-:::scESC::::::23::0:
fpr:::::::::15058500A0235D97F5D10063B188E2B695BD4743:\n"
                .into(),
            "/usr/bin/apt-config" => "Unattended-Upgrade::Origins-Pattern:: \"origin=deb.sury.org\";\nUnattended-Upgrade::Allowed-Origins:: \"Ubuntu:noble-security\";\n".into(),
            "/usr/bin/timeout" if args.contains(&"APT::Periodic") => {
                "APT::Periodic::Unattended-Upgrade \"1\";\n".into()
            }
            "/usr/bin/timeout" if args.contains(&"showhold") => self.holds.get().into(),
            "/usr/bin/timeout" => "enabled\n".into(),
            SYSTEMCTL if args.contains(&"--timestamp=unix") => self.states.borrow().clone(),
            SYSTEMCTL if args[0] == "show" => self.mains.get().into(),
            SYSTEMCTL if args[0] == "is-enabled" => "enabled\n".into(),
            SYSTEMCTL if args[0] == "is-active" => "active\n".into(),
            SYSTEMCTL => {
                if let Some(happens) = self
                    .meanwhile
                    .borrow_mut()
                    .take_if(|_| args.contains(&"reload") || args.contains(&"restart"))
                {
                    happens();
                }
                String::new()
            }
            _ => bail!("unexpected {call}"),
        })
    }

    fn packages(&self, program: &str, args: &[&str], _: Hear) -> Result<(bool, String)> {
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        let file = Self::source(args);
        if let Some((succeeded, errors)) = self.broken.borrow().get(file.as_str()) {
            return Ok((*succeeded, (*errors).into()));
        }
        for line in self.uris.borrow().get(file.as_str()).unwrap().lines() {
            let name = line.split(' ').nth(1).unwrap();
            if name.ends_with("InRelease") || name.ends_with("binary-amd64_Packages") {
                fs::write(self.lists.join(name), "x")?;
            }
        }
        Ok((true, String::new()))
    }
}

struct Fixture {
    server: Server,
    dir: tempfile::TempDir,
}

/// What `apt-get --print-uris update` says on Ubuntu 24.04 and 26.04 about one suite: also the indexes
/// that the source does not have.
fn uri(address: &str) -> String {
    let mut lines = String::new();
    for (index, end) in [
        ("", ""),
        ("main/binary-amd64/Packages", ".xz"),
        ("main/binary-all/Packages", ".xz"),
        ("main/i18n/Translation-en", ".xz"),
        ("main/dep11/Components-amd64.yml", ".xz"),
        ("main/cnf/Commands-amd64", ".xz"),
    ] {
        let address = match index {
            "" => address.to_owned(),
            index => address.replace("InRelease", index),
        };
        let name = address.split("://").nth(1).unwrap().replace('/', "_");
        lines += &format!("'{address}{end}' {name} 0 \n");
    }
    lines
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for part in ["proc", "etc/sources.list.d", "lists"] {
            fs::create_dir_all(dir.path().join(part)).unwrap();
        }
        fs::write(dir.path().join("status"), "").unwrap();
        let fixture = Self {
            server: Server {
                files: RefCell::default(),
                uris: RefCell::default(),
                broken: RefCell::default(),
                lists: dir.path().join("lists"),
                plan: Cell::new(NOTHING),
                respecting_holds: Cell::new(None),
                holds: Cell::new(""),
                installed: Cell::new("installed 8.4.29-1+debsuryorg24.04.1+1\nnot-installed \n"),
                mains: Cell::new(""),
                states: RefCell::default(),
                meanwhile: RefCell::default(),
                reject: Cell::new(""),
                calls: RefCell::default(),
                data: RefCell::default(),
            },
            dir,
        };
        fixture.source(
            "ubuntu.sources",
            &[
                "http://archive.ubuntu.com/ubuntu/dists/noble/InRelease",
                "http://archive.ubuntu.com/ubuntu/dists/noble-updates/InRelease",
                "http://security.ubuntu.com/ubuntu/dists/noble-security/InRelease",
            ],
        );
        fixture.source(
            "sokmo-php.sources",
            &["https://packages.sury.org/php/dists/noble/InRelease"],
        );
        fixture
    }

    fn source(&self, file: &'static str, addresses: &[&str]) {
        fs::write(self.dir.path().join("etc/sources.list.d").join(file), "").unwrap();
        let uris = addresses.iter().map(|address| uri(address)).collect();
        self.server.uris.borrow_mut().insert(file, uris);
    }

    fn updates(&self) -> Updates<'_, Server> {
        let dir = self.dir.path();
        Updates {
            host: &self.server,
            proc: dir.join("proc"),
            etc: dir.join("etc"),
            lists: dir.join("lists"),
            dpkg: dir.join("status"),
            dpkg_lock: dir.join("dpkg"),
            daily_lock: dir.join("daily"),
            look_lock: dir.join("look"),
            refresh_lock: dir.join("refresh"),
            began: dir.join("began"),
            patience: Duration::ZERO,
        }
    }

    fn status(&self) -> UpdatesStatus {
        self.updates().report().unwrap()
    }

    fn found(&self, kind: SourceKind) -> UpdateSource {
        let status = self.status();
        status
            .sources
            .iter()
            .find(|source| source.kind == kind)
            .unwrap()
            .clone()
    }

    fn process(&self, pid: u32, unit: &str, files: &[&str]) {
        let dir = self.dir.path().join("proc").join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let maps: String = files
            .iter()
            .map(|file| format!("7f1c2a000000-7f1c2a200000 r-xp 00000000 fc:01 1234      {file}\n"))
            .collect();
        fs::write(dir.join("maps"), maps).unwrap();
        fs::write(dir.join("cgroup"), format!("0::/{unit}\n")).unwrap();
    }

    fn unit_file(&self, name: &str, exec: &str) {
        let path = format!("/etc/systemd/system/{name}");
        self.server
            .install(&path, Some(&format!("[Service]\nExecStart={exec}\n")))
            .unwrap();
    }

    /// What apt runs before dpkg starts, at this time.
    fn dpkg_begins(&self, at: u64) -> impl FnOnce() + use<> {
        let mark = self.dir.path().join("began");
        move || {
            let command = HOOK
                .split('"')
                .nth(1)
                .unwrap()
                .replace("/usr/sbin/sokmo-agent", "/bin/sh");
            assert!(command.contains(BEGAN_PATH) && HOOK.contains("DPkg::Pre-Invoke { \""));
            let is_new = !mark.exists();
            let command = command.replace(BEGAN_PATH, mark.to_str().unwrap());
            let ran = std::process::Command::new("/bin/sh").args(["-c", &command]).status();
            assert!(ran.unwrap().success());
            if is_new {
                time(&mark, at);
            }
        }
    }

    fn dpkg_ends(&self, at: u64) {
        time(&self.dir.path().join("status"), at);
    }

    fn started(&self, units: &[(&str, u64)]) {
        let states = units.iter().map(|(name, at)| {
            format!(
                "Id={name}\nActiveState=active\nStateChangeTimestamp=@{at}\nActiveEnterTimestamp=@{at}\n\
                 ExecMainStartTimestamp=@{at}\nSlice=sokmo-sites.slice\n"
            )
        });
        *self.server.states.borrow_mut() = states.collect::<Vec<_>>().join("\n");
    }

    /// The commands that change something.
    fn changes(&self) -> Vec<String> {
        let calls = self.server.calls.take();
        calls
            .iter()
            .filter_map(|call| call.strip_prefix(&format!("{SYSTEMCTL} ")))
            .filter(|call| !call.starts_with("show") && !call.starts_with("is-"))
            .map(String::from)
            .collect()
    }
}

/// Belongs to the open file, so this process sees it as if another one held it.
fn dpkg_works(lock: &fs::File, works: bool) {
    use std::os::fd::AsRawFd;

    let mut whole: libc::flock = unsafe { std::mem::zeroed() };
    whole.l_type = if works { libc::F_WRLCK } else { libc::F_UNLCK } as libc::c_short;
    assert_eq!(unsafe { libc::fcntl(lock.as_raw_fd(), libc::F_OFD_SETLK, &whole) }, 0);
}

fn time(path: &std::path::Path, at: u64) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(at)).unwrap();
}

#[test]
fn a_look_reads_each_source_by_itself() {
    let fixture = Fixture::new();
    fixture.source("empty.list", &[]);
    assert_eq!(
        fixture.status().state(0),
        UpdatesState::Unknown,
        "before the first look"
    );
    fixture.updates().look().unwrap();
    let status = fixture.status();
    assert_eq!(status.state(0), UpdatesState::UpToDate);
    let names: Vec<_> = status.sources.iter().map(|source| source.name.as_str()).collect();
    assert_eq!(names, ["packages.sury.org", "security.ubuntu.com"]);
    let reads: Vec<_> = fixture
        .server
        .calls
        .take()
        .into_iter()
        .filter(|call| call.ends_with(" update") && !call.contains("--print-uris"))
        .collect();
    assert_eq!(reads.len(), 2);
    for read in reads {
        for option in ["sourceparts=-", "Error-Mode=any", "List-Cleanup=0"] {
            assert!(read.contains(option), "{read}");
        }
    }
}

#[test]
fn a_source_that_cannot_be_read_keeps_the_time_of_its_last_good_look() {
    let fixture = Fixture::new();
    fixture.updates().look().unwrap();
    let before = fixture.found(SourceKind::Php).read_at;
    assert!(before.is_some());
    for (succeeded, errors, expected) in [
        (false, DOWN, SourceProblem::Unreachable),
        (
            false,
            "E: The repository 'https://packages.sury.org/php noble Release' no longer has a Release file.",
            SourceProblem::Unreachable,
        ),
        (
            true,
            "W: An error occurred during the signature verification. The repository is not updated and the previous \
             index files will be used. GPG error: https://packages.sury.org/php noble InRelease: EXPKEYSIG B188E2B695BD4743",
            SourceProblem::Signature,
        ),
        (
            false,
            "E: The repository 'https://packages.sury.org/php noble InRelease' is not signed.",
            SourceProblem::Signature,
        ),
        (
            false,
            "E: Release file for https://packages.sury.org/php/dists/noble/InRelease is expired (invalid since 3d).",
            SourceProblem::Expired,
        ),
        (
            false,
            "E: Repository 'https://packages.sury.org/php noble InRelease' changed its 'Origin' value from \
             'deb.sury.org' to 'packages.sury.org'",
            SourceProblem::Renamed,
        ),
        (false, "E: Something new", SourceProblem::Unreadable),
        // apt at work says nothing new about a source that failed before.
        (false, LOCKED, SourceProblem::Unreadable),
    ] {
        fixture
            .server
            .broken
            .borrow_mut()
            .insert("sokmo-php.sources", (succeeded, errors));
        fixture.updates().look().unwrap();
        let source = fixture.found(SourceKind::Php);
        assert_eq!(source.problem, Some(expected), "{errors}");
        assert_eq!(source.read_at, before);
        assert_eq!(fixture.found(SourceKind::Ubuntu).problem, None);
        assert_eq!(fixture.status().state(0), UpdatesState::Unknown, "{errors}");
    }
    // A harmless warning is not a failed look.
    let warning = (
        true,
        "W: https://example.com/InRelease: Key is stored in legacy trusted.gpg keyring",
    );
    fixture.server.broken.borrow_mut().insert("sokmo-php.sources", warning);
    fixture.updates().look().unwrap();
    assert_eq!(fixture.found(SourceKind::Php).problem, None);
    // After a good look, a busy one changes nothing.
    fixture
        .server
        .broken
        .borrow_mut()
        .insert("sokmo-php.sources", (false, LOCKED));
    fixture.updates().look().unwrap();
    assert_eq!(fixture.found(SourceKind::Php).problem, Some(SourceProblem::Busy));
    assert_eq!(fixture.status().state(0), UpdatesState::UpToDate);
}

#[test]
fn a_source_that_was_never_read_or_is_gone_is_unknown() {
    let fixture = Fixture::new();
    fixture
        .server
        .broken
        .borrow_mut()
        .insert("sokmo-php.sources", (false, DOWN));
    fixture.updates().look().unwrap();
    assert_eq!(fixture.found(SourceKind::Php).read_at, None);
    assert_eq!(fixture.status().state(0), UpdatesState::Unknown);

    // PHP is installed, and its file is gone or has no active line.
    let fixture = Fixture::new();
    fixture.source("sokmo-php.sources", &[]);
    fixture.updates().look().unwrap();
    assert_eq!(fixture.found(SourceKind::Php).problem, Some(SourceProblem::Missing));
    assert_eq!(fixture.status().state(0), UpdatesState::Unknown);
    fixture.server.installed.set("");
    fixture.updates().look().unwrap();
    assert_eq!(fixture.status().state(0), UpdatesState::UpToDate);
    fixture.server.installed.set("installed 18.8-1.pgdg24.04+1\n");
    fixture.updates().look().unwrap();
    assert_eq!(
        fixture.found(SourceKind::Postgresql).problem,
        Some(SourceProblem::Missing)
    );
}

#[test]
fn lists_that_someone_emptied_are_not_an_answer() {
    let fixture = Fixture::new();
    fixture.updates().look().unwrap();
    for entry in fs::read_dir(&fixture.server.lists).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    assert_eq!(fixture.status().state(0), UpdatesState::Unknown);
}

#[test]
fn a_look_waits_for_apts_own_work_and_then_gives_up() {
    let fixture = Fixture::new();
    fixture.updates().look().unwrap();
    let before = fixture.found(SourceKind::Ubuntu).read_at;
    fixture.server.calls.take();
    let daily = host::lock(fixture.dir.path().join("daily")).unwrap();
    fixture.updates().look().unwrap();
    drop(daily);
    let source = fixture.found(SourceKind::Ubuntu);
    assert_eq!((source.problem, source.read_at), (Some(SourceProblem::Busy), before));
    // The last good look is still fresh.
    assert_eq!(fixture.status().state(0), UpdatesState::UpToDate);
    assert!(
        !fixture
            .server
            .calls
            .take()
            .iter()
            .any(|call| call.contains("Error-Mode=any"))
    );
}

#[test]
fn what_waits_is_counted_again_only_after_a_change() {
    let fixture = Fixture::new();
    fixture.server.plan.set(ONE);
    fixture.updates().look().unwrap();
    let status = fixture.status();
    keep("updates-status", &status);
    assert_eq!(status.state(0), UpdatesState::Behind);
    let waiting = status.waiting.unwrap();
    assert_eq!(
        (waiting[0].kind, waiting[0].release.as_deref()),
        (WaitingKind::Php, Some("8.4.29"))
    );

    fixture.server.plan.set(NOTHING);
    let plans = || {
        fixture
            .server
            .calls
            .take()
            .iter()
            .filter(|call| call.contains(" -s "))
            .count()
    };
    plans();
    assert_eq!(fixture.status().state(0), UpdatesState::Behind);
    assert_eq!(plans(), 0);
    let later = SystemTime::now() + Duration::from_secs(60);
    let status_file = fs::File::options()
        .write(true)
        .open(fixture.dir.path().join("status"))
        .unwrap();
    status_file.set_modified(later).unwrap();
    assert_eq!(fixture.status().state(0), UpdatesState::UpToDate);
    assert_eq!(plans(), 1);
}

#[test]
fn a_hold_stops_the_matching_development_package_but_not_an_unrelated_fix() {
    let fixture = Fixture::new();
    fixture.server.holds.set("libc6\nsokmo-agent\n");
    fixture.server.plan.set(
        "3 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.
Inst libc6 [1] (2 Ubuntu:24.04/noble-security [amd64])
Inst libc6-dev [1] (2 Ubuntu:24.04/noble-security [amd64])
Inst php8.4-cli [8.4.28] (8.4.29-1+debsuryorg24.04.1+1 noble [amd64])",
    );
    fixture.server.respecting_holds.set(Some(
        "The following packages have been kept back:
  libc6 libc6-dev
1 upgraded, 0 newly installed, 0 to remove and 2 not upgraded.
Inst php8.4-cli [8.4.28] (8.4.29-1+debsuryorg24.04.1+1 noble [amd64])",
    ));
    fixture.updates().look().unwrap();
    let status = fixture.status();
    let waiting = status.waiting.as_ref().unwrap();
    assert_eq!(waiting.len(), 3);
    assert_eq!(waiting[1].held.as_deref(), Some("libc6"));
    assert!(waiting[1].by_hand);
    assert!(waiting[2].by_hand);
    assert_eq!(waiting[2].held, None);
    assert_eq!(serde_json::to_value(&waiting[2]).unwrap()["blocked_by_hold"], true);
    assert_eq!(waiting[0].kind, WaitingKind::Php);
    assert!(!waiting[0].by_hand);
    keep("updates-status.holds", &status);
}

#[test]
fn a_hold_on_the_agent_is_reported_even_when_nothing_waits() {
    let fixture = Fixture::new();
    fixture.server.holds.set("sokmo-agent\n");
    fixture.updates().look().unwrap();
    let answer = serde_json::to_value(fixture.status()).unwrap();
    assert_eq!(answer["waiting"], serde_json::json!([]));
    assert_eq!(answer["agent_held"], true);
    assert_eq!(
        fixture
            .server
            .calls
            .borrow()
            .iter()
            .filter(|call| call.contains("showhold"))
            .count(),
        1
    );
}

#[test]
fn an_unreadable_plan_with_holds_does_not_promise_automatic_updates() {
    let fixture = Fixture::new();
    fixture.server.holds.set("libc6\n");
    fixture.server.plan.set(ONE);
    fixture.server.respecting_holds.set(Some("incomplete"));
    fixture.updates().look().unwrap();
    assert_eq!(fixture.status().waiting, None);
}

#[test]
fn an_answer_of_apt_that_nobody_understands_is_unknown() {
    let fixture = Fixture::new();
    fixture.server.plan.set("Upgrading:\n  php8.4-cli\n");
    fixture.updates().look().unwrap();
    let status = fixture.status();
    assert_eq!(status.waiting, None);
    assert_eq!(status.state(0), UpdatesState::Unknown);
    // A state file from another version is like none.
    fixture.server.install(STATE, Some("{\"sources\":7}")).unwrap();
    assert_eq!(fixture.status().state(0), UpdatesState::Unknown);
}

#[test]
fn only_code_from_replaced_files_under_usr_counts() {
    let read = |lines: &[&str]| replaced(&lines.iter().map(|line| format!("7f-7f {line}\n")).collect::<String>());
    let ssl = "r-xp 0 fc:01 1  /usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)";
    let fpm = "r-xp 0 fc:01 1  /usr/sbin/php-fpm8.4";
    assert_eq!(read(&[fpm]), None);
    assert_eq!(read(&[fpm, ssl]), Some(false));
    assert_eq!(
        read(&[ssl, "r-xp 0 fc:01 1  /usr/lib/php/20240924/redis.so (deleted)"]),
        Some(true)
    );
    assert_eq!(
        read(&["r-xp 0 fc:01 1  /usr/lib/x86_64-linux-gnu/libpcre2-8.so.0.15.0 (deleted)"]),
        Some(true)
    );
    assert_eq!(
        read(&[
            "rw-s 0 00:01 9  /dev/zero (deleted)",
            "rw-s 0 00:01 9  /tmp/.ZendSem.x (deleted)",
            "r-xp 0 fc:01 1  /home/shop/releases/1/shop (deleted)",
            "r--p 0 fc:01 1  /usr/share/locale/en/messages.mo (deleted)",
        ]),
        None
    );
}

#[test]
fn an_installed_mysql_or_mariadb_needs_its_source() -> Result<()> {
    let fixture = Fixture::new();
    let mysql = (SourceKind::Mysql, "repo.mysql.com");
    assert!(!fixture.updates().expected()?.contains(&mysql));
    // Removed, but its settings are still there.
    fixture
        .server
        .installed
        .set("config-files 9.7.4.1-1ubuntu24.04 mysql-community-server\n");
    assert!(!fixture.updates().expected()?.contains(&mysql));
    fixture
        .server
        .installed
        .set("installed 9.7.4.1-1ubuntu24.04 mysql-community-server\n");
    assert!(fixture.updates().expected()?.contains(&mysql));
    assert_eq!(service_kind("mysql.service"), OldFilesKind::Mysql);
    let mariadb = (SourceKind::Mariadb, "deb.mariadb.org");
    assert!(!fixture.updates().expected()?.contains(&mariadb));
    // The one of Ubuntu comes from Ubuntu.
    fixture
        .server
        .installed
        .set("installed 1:10.11.14-0ubuntu0.24.04.1 mariadb-server\n");
    assert!(!fixture.updates().expected()?.contains(&mariadb));
    fixture
        .server
        .installed
        .set("installed 1:12.3.4+maria~ubu2404 mariadb-server\n");
    assert!(fixture.updates().expected()?.contains(&mariadb));
    // Every panel knows this word, and tells the two by the name of the unit.
    assert_eq!(service_kind("mariadb.service"), OldFilesKind::Mysql);
    Ok(())
}

#[test]
fn an_installed_web_server_needs_its_source() -> Result<()> {
    let fixture = Fixture::new();
    let expected = |installed| {
        fixture.server.installed.set(installed);
        fixture.updates().expected()
    };
    let nginx = (SourceKind::Nginx, "nginx.org");
    let caddy = (SourceKind::Caddy, "dl.cloudsmith.io");
    assert!(expected("installed 1.30.9-1~noble nginx\n")?.contains(&nginx));
    assert!(expected("installed 2.11.9 caddy\n")?.contains(&caddy));
    // The ones of Ubuntu come from Ubuntu.
    for installed in [
        "installed 1.24.0-2ubuntu7.23 nginx\n",
        "installed 2.6.2-6 caddy\n",
        "installed 2.6.2-6ubuntu0.24.04.3 caddy\n",
        "config-files 1.30.9-1~noble nginx\n",
        "installed 1.30.9+0.9.4-1~noble nginx-module-njs\n",
    ] {
        assert_eq!(expected(installed)?.len(), 1, "{installed}");
    }
    Ok(())
}

/// Somebody can keep all sources in one file.
#[test]
fn a_source_that_shares_a_file_is_not_missing() -> Result<()> {
    let fixture = Fixture::new();
    fixture.source(
        "ubuntu.sources",
        &[
            "http://security.ubuntu.com/ubuntu/dists/noble-security/InRelease",
            "https://nginx.org/packages/ubuntu/dists/noble/InRelease",
        ],
    );
    fixture
        .server
        .installed
        .set("installed 1.30.9-1~noble nginx\ninstalled 2.11.9 caddy\n");
    fixture.updates().look()?;
    let missing: Vec<SourceKind> = fixture
        .status()
        .sources
        .iter()
        .filter(|source| source.problem == Some(SourceProblem::Missing))
        .map(|source| source.kind)
        .collect();
    assert_eq!(missing, [SourceKind::Caddy]);
    Ok(())
}

#[test]
fn the_sources_of_web_servers_have_their_kind() {
    let kind = |address| {
        let found = target(&uri(address)).unwrap().unwrap();
        (found.kind, found.name)
    };
    assert_eq!(
        kind("https://nginx.org/packages/ubuntu/dists/noble/InRelease"),
        (SourceKind::Nginx, "nginx.org".into())
    );
    assert_eq!(
        kind("https://dl.cloudsmith.io/public/caddy/stable/deb/debian/dists/any-version/InRelease"),
        (SourceKind::Caddy, "dl.cloudsmith.io".into())
    );
    assert_eq!(
        kind("https://dl.cloudsmith.io/public/example/stable/deb/debian/dists/any-version/InRelease").0,
        SourceKind::Other
    );
}

/// Every word about updates that came with 0.17.0, in one answer that the panel's own test reads.
#[test]
fn an_answer_names_the_web_servers_and_who_installs_them() {
    let fixture = Fixture::new();
    fixture.source(
        "nginx.list",
        &["https://nginx.org/packages/ubuntu/dists/noble/InRelease"],
    );
    fixture.source(
        "caddy-stable.list",
        &["https://dl.cloudsmith.io/public/caddy/stable/deb/debian/dists/any-version/InRelease"],
    );
    fixture.server.broken.borrow_mut().insert(
        "nginx.list",
        (
            false,
            "E: Repository 'https://nginx.org/packages/ubuntu noble InRelease' changed its 'Origin' value from 'a' to 'b'",
        ),
    );
    let php = fixture.dir.path().join("etc/sources.list.d/sokmo-php.sources");
    fs::write(php, "Types: deb\nSigned-By: /usr/share/keyrings/sokmo-php.asc\n").unwrap();
    fixture.server.holds.set("nginx\n");
    fixture.server.plan.set(
        "3 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.
Inst nginx [1.30.8-1~noble] (1.30.9-1~noble nginx:stable [amd64])
Inst caddy [2.11.8] (2.11.9 source=none:any-version [amd64])
Inst sokmo-agent [0.15.0] (0.16.0 Sokmo:stable [amd64])\n",
    );
    fixture.updates().look().unwrap();
    assert_eq!(fixture.found(SourceKind::Nginx).problem, Some(SourceProblem::Renamed));
    assert_eq!(fixture.found(SourceKind::Php).key_ends, Some(1_833_274_803));
    let status = fixture.status();
    let waiting: Vec<_> = status.waiting.iter().flat_map(|all| all.iter()).collect();
    assert_eq!(waiting[0].held.as_deref(), Some("nginx"));
    assert_eq!(
        waiting.iter().map(|one| (one.kind, one.by_hand)).collect::<Vec<_>>(),
        [
            (WaitingKind::Nginx, true),
            (WaitingKind::Caddy, true),
            (WaitingKind::Sokmo, false)
        ]
    );
    keep("updates-status.web-servers", &status);
}

#[test]
fn a_look_puts_a_missing_key_back_and_says_when_a_key_ends() {
    let fixture = Fixture::new();
    let source = "# Managed by Sokmo. The stable branch.\ndeb \
                  [signed-by=/usr/share/keyrings/nginx-archive-keyring.gpg] https://nginx.org/packages/ubuntu noble nginx\n";
    let file = fixture.dir.path().join("etc/sources.list.d/sokmo-php.sources");
    fs::write(file, "Types: deb\nSigned-By: /usr/share/keyrings/sokmo-php.asc\n").unwrap();
    fixture
        .server
        .install("/etc/apt/sources.list.d/nginx.list", Some(source))
        .unwrap();
    fixture.updates().look().unwrap();
    assert_eq!(
        fixture.server.data.take(),
        ["/usr/share/keyrings/nginx-archive-keyring.gpg"]
    );
    let php = fixture.found(SourceKind::Php);
    assert_eq!((php.key_ends, php.agent_renews_key), (Some(1_833_274_803), true));
    assert!(!fixture.found(SourceKind::Ubuntu).agent_renews_key);
    assert_eq!(fixture.found(SourceKind::Ubuntu).key_ends, None);
}

#[test]
fn a_process_belongs_to_a_service_a_site_or_nothing() {
    for (group, expected) in [
        (
            "0::/sokmo.slice/sokmo-sites.slice/shop-web.service\n",
            Some(("shop-web.service", true)),
        ),
        ("0::/system.slice/caddy.service\n", Some(("caddy.service", false))),
        (
            "0::/system.slice/system-postgresql.slice/postgresql@18-main.service\n",
            Some(("postgresql@18-main.service", false)),
        ),
        ("0::/system.slice/ssh.service/child\n", Some(("ssh.service", false))),
        ("0::/init.scope\n", Some(("init.scope", false))),
        ("0::/user.slice/user-1000.slice/session-3.scope\n", None),
        (
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.service\n",
            None,
        ),
        ("0::/system.slice/docker-1f2e.scope\n", None),
        ("0::/system.slice/run-r1.service\n", None),
        (
            "0::/system.slice/sokmo-job-019b4d3c-7a00-7c3e-9b1a-0123456789ab.service\n",
            None,
        ),
        (
            "0::/system.slice/sokmo-build-019b4d3c-7a00-7c3e-9b1a-0123456789ab.service\n",
            None,
        ),
        ("0::/system.slice/sokmo-build-step.service\n", None),
        (
            "0::/system.slice/sokmo-build-shop-web.service\n",
            Some(("sokmo-build-shop-web.service", false)),
        ),
        ("", None),
    ] {
        assert_eq!(unit(group), expected, "{group}");
    }
}

fn record(id: u64, php: bool) -> Record {
    let mut site = spec(id);
    if php {
        site.runtime = Some(sokmo_engine::Runtime::Php);
        site.php = Some(sokmo_engine::php::PhpVersion::V8_4);
    }
    Record {
        site,
        user: format!("site_{id}"),
        uid: 1000,
        installed: Default::default(),
        coming: Default::default(),
    }
}

#[test]
fn old_files_name_the_site_or_the_service() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    let records = [record(1, false), record(2, true)];
    let (rust, php) = (records[0].site.target().unwrap(), records[1].site.target().unwrap());
    fixture.process(10, &format!("{SLICE}/{}", rust.web_unit()), ssl);
    fixture.process(11, &format!("{SLICE}/{}", rust.worker_units()[0]), ssl);
    fixture.process(
        20,
        &format!("{SLICE}/{}", php.web_unit()),
        &["/usr/sbin/php-fpm8.4 (deleted)"],
    );
    fixture.process(
        30,
        "system.slice/system-postgresql.slice/postgresql@18-main.service",
        ssl,
    );
    fixture.process(40, "system.slice/caddy.service", ssl);
    fixture.process(50, "system.slice/dbus.service", ssl);
    // An old child of a service that was reloaded, and one with the new files.
    fixture.process(60, "system.slice/ssh.service", ssl);
    fixture.process(70, "system.slice/cron.service", &["/usr/sbin/cron"]);
    let mains = [
        (rust.web_unit(), 10),
        (rust.worker_units()[0].clone(), 11),
        (php.web_unit(), 20),
        ("postgresql@18-main.service".into(), 30),
        ("caddy.service".into(), 40),
        ("dbus.service".into(), 50),
        ("ssh.service".into(), 61),
    ];
    let text = mains
        .map(|(name, pid)| format!("MainPID={pid}\nId={name}\n"))
        .join("\n");
    fixture.server.mains.set(Box::leak(text.into_boxed_str()));

    let entry = |kind, site, unit: Option<&str>, php| OldFiles {
        kind,
        site,
        unit: unit.map(String::from),
        php,
    };
    assert_eq!(
        fixture
            .updates()
            .old_files(&registry::Inventory {
                records: records.into(),
                ..Default::default()
            })
            .unwrap(),
        [
            entry(OldFilesKind::PhpSite, Some(2), None, true),
            entry(OldFilesKind::Site, Some(1), None, false),
            entry(
                OldFilesKind::Postgresql,
                None,
                Some("postgresql@18-main.service"),
                false
            ),
            entry(OldFilesKind::Service, None, Some("caddy.service"), false),
            entry(OldFilesKind::Server, None, Some("dbus.service"), false),
        ]
    );
}

#[test]
fn a_refresh_reloads_php_sites_and_nothing_else() {
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    for (name, exec, expected) in [
        (
            "shop-web.service",
            "/usr/sbin/php-fpm8.4 --nodaemonize",
            Some("reload shop-web.service"),
        ),
        (
            "shop-worker@2.service",
            "/usr/bin/php8.4 /home/shop/shop/current/artisan queue:work",
            Some("--no-block try-restart shop-worker@2.service"),
        ),
        ("shop-scheduler.service", "/usr/bin/php8.4 artisan schedule:run", None),
        (
            "api-web.service",
            "/usr/bin/env SERVER_PORT=8101 /home/api/api/current/api",
            None,
        ),
        ("api-worker@1.service", "/home/api/api/current/api queue:work", None),
    ] {
        let fixture = Fixture::new();
        fixture.unit_file(&template(name), exec);
        fixture.process(50, &format!("{SLICE}/{name}"), ssl);
        fixture.process(51, "system.slice/caddy.service", ssl);
        let mains = format!("MainPID=50\nId={name}\n\nMainPID=51\nId=caddy.service\n");
        fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
        fixture.updates().reload_sites().unwrap();
        assert_eq!(fixture.changes(), expected.into_iter().collect::<Vec<_>>(), "{name}");
    }
}

#[test]
fn nothing_reloads_while_dpkg_works() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    fixture.process(50, &format!("{SLICE}/shop-web.service"), ssl);
    fixture.server.mains.set("MainPID=50\nId=shop-web.service\n");
    let updates = fixture.updates();
    let changes = Changes::in_folder(&System, fixture.dir.path(), updates.dpkg_lock.clone(), Duration::ZERO);

    let dpkg = fs::File::create(&updates.dpkg_lock).unwrap();
    dpkg_works(&dpkg, true);
    // A refresh has this lock while it waits for dpkg, and the person at the button does not wait.
    let waits = host::lock(&updates.refresh_lock).unwrap();
    let refused = std::thread::scope(|scope| {
        let (tell, told) = std::sync::mpsc::channel();
        let locks = (updates.dpkg_lock.clone(), updates.refresh_lock.clone());
        scope.spawn(move || {
            let fixture = Fixture::new();
            let updates = Updates {
                dpkg_lock: locks.0,
                refresh_lock: locks.1,
                ..fixture.updates()
            };
            let _ = tell.send(
                updates
                    .restart(Duration::ZERO)
                    .map(drop)
                    .map_err(|error| error.to_string()),
            );
        });
        let answer = told.recv_timeout(Duration::from_secs(5));
        drop(waits);
        answer
    });
    assert_eq!(refused.unwrap().unwrap_err(), sokmo_engine::updates::INSTALLING);
    assert_eq!(
        updates.restart(Duration::ZERO).map(drop).unwrap_err().to_string(),
        sokmo_engine::updates::INSTALLING
    );
    fixture.dpkg_begins(1_798_000_000)();
    assert!(updates.refresh(&changes).is_err(), "the wait is over");
    // dpkg begins between the look at its lock and this.
    assert!(updates.reload_sites().is_err());
    fixture.dpkg_begins(1_798_000_060)();
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    dpkg_works(&dpkg, false);
    fixture.unit_file("blog-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    fixture.started(&[("blog-web.service", 1_798_000_030)]);
    updates.restart(Duration::ZERO).unwrap().1.unwrap();
    assert_eq!(
        fixture.changes(),
        ["reload blog-web.service", "reload shop-web.service"]
    );
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    // Whether the sites answer afterwards is not part of this.
    let _ = updates.refresh(&changes);
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
}

#[test]
fn a_php_site_that_started_while_dpkg_worked_reloads_afterwards() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    for name in ["shop", "late", "old", "last"] {
        fixture.unit_file(&format!("{name}-web.service"), "/usr/sbin/php-fpm8.4 --nodaemonize");
    }
    fixture.unit_file("shop-worker@.service", "/usr/bin/php8.4 artisan queue:work");
    fixture.unit_file("api-web.service", "/home/api/api/current/api");
    fixture.unit_file("reports-web.service", "/usr/sbin/php-fpm8.4");
    fixture.started(&[
        ("shop-web.service", BEGAN + 30),
        ("shop-worker@1.service", BEGAN + 30),
        ("api-web.service", BEGAN + 30),
        // Its open requests kept the new PHP waiting until dpkg worked.
        ("late-web.service", BEGAN - 5),
        ("old-web.service", BEGAN - 3600),
        ("last-web.service", BEGAN + 125),
    ]);
    let other = "\nId=reports-web.service\nActiveState=active\nStateChangeTimestamp=@1798000030\nSlice=system.slice\n";
    let off =
        "\nId=last-worker@1.service\nActiveState=inactive\nStateChangeTimestamp=@1798000030\nSlice=sokmo-sites.slice\n";
    fixture.server.states.borrow_mut().push_str(&format!("{other}{off}"));
    let updates = fixture.updates();
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new(), "dpkg did not work");

    fixture.dpkg_begins(BEGAN)();
    // unattended-upgrades works in steps.
    fixture.dpkg_begins(BEGAN + 60)();
    fixture.dpkg_ends(BEGAN + 120);
    updates.reload_sites().unwrap();
    let expected = [
        "reload late-web.service",
        "reload shop-web.service",
        "--no-block try-restart shop-worker@1.service",
    ];
    assert_eq!(fixture.changes(), expected);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new(), "once is enough");
}

#[test]
fn a_site_that_reloads_when_dpkg_begins_again_reloads_once_more() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    fixture.process(50, &format!("{SLICE}/shop-web.service"), ssl);
    fixture.server.mains.set("MainPID=50\nId=shop-web.service\n");
    fixture.started(&[("shop-web.service", BEGAN - 3600)]);
    fixture.dpkg_begins(BEGAN)();
    fixture.dpkg_ends(BEGAN + 10);

    // The look at dpkg's lock was before this.
    *fixture.server.meanwhile.borrow_mut() = Some(Box::new(fixture.dpkg_begins(BEGAN + 60)));
    let updates = fixture.updates();
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);

    // It has the new library, and perhaps not each extension.
    fixture.process(50, &format!("{SLICE}/shop-web.service"), &[]);
    fixture.started(&[("shop-web.service", BEGAN + 60)]);
    fixture.dpkg_ends(BEGAN + 90);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    fixture.started(&[("shop-web.service", BEGAN + 91)]);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());
}

#[test]
fn an_installation_that_begins_during_a_restart_stops_it() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    let mut mains = String::new();
    for (pid, name) in (50..).zip(["blog-web.service", "shop-web.service"]) {
        fixture.unit_file(name, "/usr/sbin/php-fpm8.4 --nodaemonize");
        fixture.process(pid, &format!("{SLICE}/{name}"), ssl);
        mains += &format!("MainPID={pid}\nId={name}\n\n");
    }
    fixture.process(60, "system.slice/redis-server.service", ssl);
    mains += "MainPID=60\nId=redis-server.service\n";
    fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
    let updates = fixture.updates();
    let dpkg = fs::File::create(&updates.dpkg_lock).unwrap();
    let begins = dpkg.try_clone().unwrap();
    *fixture.server.meanwhile.borrow_mut() = Some(Box::new(move || dpkg_works(&begins, true)));

    let error = updates.restart(Duration::ZERO).map(drop).unwrap_err().to_string();
    assert_eq!(error, INSTALLING);
    assert_eq!(fixture.changes(), ["reload blog-web.service"]);

    // The rest is for the refresh after it.
    dpkg_works(&dpkg, false);
    fixture.process(50, &format!("{SLICE}/blog-web.service"), &[]);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);

    // A site that cannot reload holds up no service.
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.restart(Duration::ZERO).unwrap().1.is_err());
    assert_eq!(
        fixture.changes(),
        ["reload shop-web.service", "restart redis-server.service"]
    );
}

#[test]
fn an_installation_that_begins_between_two_services_stops_the_restart() {
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    for (names, only) in [
        (["caddy.service", "redis-server.service"], "restart caddy.service"),
        (
            ["sokmo-web.service", "sokmo-worker.service"],
            "--no-block restart sokmo-web.service",
        ),
    ] {
        let fixture = Fixture::new();
        let mut mains = String::new();
        for (pid, name) in (50..).zip(names) {
            fixture.process(pid, &format!("system.slice/{name}"), ssl);
            mains += &format!("MainPID={pid}\nId={name}\n\n");
        }
        fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
        let updates = fixture.updates();
        let dpkg = fs::File::create(&updates.dpkg_lock).unwrap();
        *fixture.server.meanwhile.borrow_mut() = Some(Box::new(move || {
            dpkg_works(&dpkg, true);
            // The lock ends with the file.
            std::mem::forget(dpkg);
        }));
        let error = updates.restart(Duration::ZERO).map(drop).unwrap_err().to_string();
        assert_eq!((error.as_str(), fixture.changes()), (INSTALLING, vec![only.to_owned()]));
    }
}

#[test]
fn a_person_does_not_wait_for_a_refresh_and_hears_what_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("refresh");
    let _refresh = host::lock(&path).unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let fixture = Fixture::new();
        let updates = Updates {
            refresh_lock: path,
            ..fixture.updates()
        };
        let refused = updates.restart(Duration::ZERO).map(drop);
        let _ = tell.send(refused.map_err(|error| error.to_string()));
    });
    let answer = told.recv_timeout(Duration::from_secs(5));
    assert_eq!(
        answer.expect("it waits").unwrap_err(),
        sokmo_engine::updates::RESTARTING
    );
}

#[test]
fn a_site_that_could_not_reload_after_dpkg_gets_another_try() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    for name in ["blog-web.service", "shop-web.service"] {
        fixture.unit_file(name, "/usr/sbin/php-fpm8.4 --nodaemonize");
    }
    fixture.started(&[("blog-web.service", BEGAN + 30), ("shop-web.service", BEGAN + 30)]);
    fixture.dpkg_begins(BEGAN)();
    fixture.dpkg_ends(BEGAN + 60);
    let updates = fixture.updates();
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.reload_sites().is_err());
    assert_eq!(
        fixture.changes(),
        ["reload blog-web.service", "reload shop-web.service"]
    );

    // A reload that fails also moves the time of the state.
    let states = |shop: u64| {
        let unit = |name: &str, started: u64| {
            format!(
                "Id={name}-web.service\nActiveState=active\nStateChangeTimestamp=@{}\nActiveEnterTimestamp=@{started}\n\
                 ExecMainStartTimestamp=@{started}\nSlice=sokmo-sites.slice\n",
                BEGAN + 80
            )
        };
        *fixture.server.states.borrow_mut() = [unit("blog", BEGAN + 30), unit("shop", shop)].join("\n");
    };
    states(BEGAN + 30);
    assert!(updates.reload_left().is_err());
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    fixture.server.reject.set("");
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    // A new process since then needs nothing.
    fixture.started(&[("blog-web.service", BEGAN + 80), ("shop-web.service", BEGAN + 30)]);
    fixture.dpkg_begins(BEGAN)();
    fixture.server.reject.set("reload shop-web.service");
    assert!(updates.reload_sites().is_err());
    fixture.changes();
    fixture.server.reject.set("");
    states(BEGAN + 70);
    updates.reload_left().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());
    assert!(!updates.began.with_extension("seen").exists() && !updates.began.with_extension("failed").exists());
}

#[test]
fn php_that_still_starts_when_dpkg_is_done_reloads_later() {
    const BEGAN: u64 = 1_798_000_000;
    let fixture = Fixture::new();
    fixture.unit_file("shop-web.service", "/usr/sbin/php-fpm8.4 --nodaemonize");
    let state = |state: &str, changed: u64, active: u64| {
        *fixture.server.states.borrow_mut() = format!(
            "Id=shop-web.service\nActiveState={state}\nStateChangeTimestamp=@{changed}\n\
             ActiveEnterTimestamp=@{active}\nExecMainStartTimestamp=@{}\nSlice=sokmo-sites.slice\n",
            BEGAN + 59
        );
    };
    fixture.dpkg_begins(BEGAN)();
    fixture.dpkg_ends(BEGAN + 60);
    let updates = fixture.updates();
    state("activating", BEGAN + 59, BEGAN - 3600);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    // PHP reads its extensions when it starts, and not when it is ready.
    state("active", BEGAN + 70, BEGAN + 70);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), ["reload shop-web.service"]);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());

    // Somebody else reloaded it before the refresh.
    fixture.dpkg_begins(BEGAN)();
    state("active", BEGAN + 75, BEGAN + 70);
    updates.reload_sites().unwrap();
    assert_eq!(fixture.changes(), Vec::<String>::new());
}

#[test]
fn a_mark_that_comes_at_the_same_moment_is_not_lost() {
    let fixture = Fixture::new();
    let updates = fixture.updates();
    let seen = updates.began.with_extension("seen");
    for _ in 0..5000 {
        let apt = std::thread::spawn({
            let mark = updates.began.clone();
            move || fs::write(mark, "").unwrap()
        });
        while !apt.is_finished() {
            updates.take_mark().unwrap();
        }
        apt.join().unwrap();
        assert!(updates.began.exists() || seen.exists());
        let _ = fs::remove_file(&updates.began);
        let _ = fs::remove_file(&seen);
    }
}

#[test]
fn a_restart_renews_services_and_leaves_the_rest_alone() {
    let fixture = Fixture::new();
    let ssl = &["/usr/lib/x86_64-linux-gnu/libssl.so.3 (deleted)"][..];
    let names = [
        "sokmo-web.service",
        "caddy.service",
        "postgresql@18-main.service",
        "systemd-logind.service",
        "redis-server.service",
        "mariadb.service",
    ];
    let mut mains = String::new();
    for (pid, name) in (50..).zip(names) {
        fixture.process(pid, &format!("system.slice/{name}"), ssl);
        mains += &format!("MainPID={pid}\nId={name}\n\n");
    }
    fixture.process(1, "init.scope", ssl);
    fixture.server.mains.set(Box::leak(mains.into_boxed_str()));
    // It is no reason to restart the MySQL of Sokmo.
    let old = |kind| fixture.updates().is_old(kind).unwrap();
    assert!(old(DatabaseKind::Mariadb) && old(DatabaseKind::Postgresql) && !old(DatabaseKind::Mysql));
    fixture.updates().restart_services().unwrap();
    assert_eq!(
        fixture.changes(),
        [
            "restart caddy.service",
            "restart redis-server.service",
            "--no-block restart sokmo-web.service",
        ]
    );
    fixture.server.reject.set("restart caddy.service");
    let error = fixture.updates().restart_services().unwrap_err().to_string();
    assert!(error.contains("caddy.service") && fixture.changes().len() == 3);
}

#[test]
fn every_server_gets_the_timer_and_the_hook_once() {
    let fixture = Fixture::new();
    configure(&fixture.server).unwrap();
    assert_eq!(
        fixture.changes(),
        [
            "daemon-reload",
            "reenable sokmo-updates.timer",
            "restart sokmo-updates.timer",
            "--no-block start sokmo-updates.service",
        ]
    );
    let hook = fixture.server.config(HOOK_PATH).unwrap().unwrap();
    // With a name of its own, needrestart leaves it alone. Two at a time need two names.
    assert!(
        hook.contains("--no-block --collect --unit=sokmo-refresh-$$ /usr/sbin/sokmo-agent updates refresh </dev/null")
    );
    assert!(include_str!("../../../../ops/provision/02-packages.sh").contains("qr(^sokmo-(job|build|refresh)-"));
    fixture.server.install(STATE, Some("{}")).unwrap();
    configure(&fixture.server).unwrap();
    assert!(fixture.changes().is_empty());
    // With a new key, nobody waits for the next look.
    let source = "# Managed by Sokmo.\ndeb [signed-by=/usr/share/keyrings/nginx-archive-keyring.gpg] x y z\n";
    fixture
        .server
        .install("/etc/apt/sources.list.d/nginx.list", Some(source))
        .unwrap();
    // Also when another key fails: at the next try, this one is no change any more.
    let postgresql = "/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc";
    let source = format!("# Managed by Sokmo.\nSigned-By: {postgresql}\n");
    for (path, text) in [
        ("/etc/apt/sources.list.d/pgdg.sources", &*source),
        (postgresql, "a key"),
    ] {
        fixture.server.install(path, Some(text)).unwrap();
    }
    fixture.server.reject.set(postgresql);
    assert!(configure(&fixture.server).is_err());
    assert_eq!(fixture.changes(), ["--no-block start sokmo-updates.service"]);
}

#[test]
fn a_password_in_a_url_never_becomes_a_name() {
    let found = target("'https://user:secret@packages.example.com:8443/deb/dists/stable/InRelease' packages.example.com_deb_dists_stable_InRelease 0 \n")
        .unwrap()
        .unwrap();
    assert_eq!(
        (found.kind, found.name.as_str()),
        (SourceKind::Other, "packages.example.com")
    );
    assert_eq!(found.lists, ["packages.example.com_deb_dists_stable_"]);
    let found = target("'file:/srv/packages/dists/stable/InRelease' _srv_packages_dists_stable_InRelease 0 \n")
        .unwrap()
        .unwrap();
    assert_eq!((found.kind, found.name.as_str()), (SourceKind::Other, "/srv/packages"));
    assert!(target("Reading package lists...\n").unwrap().is_none());
    assert!(target("'nonsense").is_err());
}

#[test]
fn only_these_commands_exist_and_none_takes_input() {
    for args in [&["look", "now"][..], &["install"], &[]] {
        assert_eq!(execute(args, b"").unwrap_err().to_string(), "Unknown operation");
    }
    assert_eq!(execute(&["status"], b"x").unwrap_err().to_string(), "Unexpected input");
}

#[test]
fn reboot_plan_in_the_live_answer_is_distinct_from_unknown() -> Result<()> {
    let fixture = Fixture::new();
    let plan = || serde_json::to_value(fixture.status()).unwrap()["reboot_plan"].clone();
    let path = "/run/systemd/shutdown/scheduled";
    assert_eq!(plan(), "none");
    fixture
        .server
        .install(path, Some("MODE=reboot\nUSEC=1798578000000000\n"))?;
    assert_eq!(plan(), serde_json::json!({"at": 1798578000}));
    fixture
        .server
        .install(path, Some("MODE=poweroff\nUSEC=1798578000000000\n"))?;
    assert_eq!(plan(), "none");
    fixture.server.install(path, Some("MODE=reboot\nUSEC=bad\n"))?;
    assert!(plan().is_null());
    Ok(())
}

#[test]
fn damaged_neighbour_does_not_hide_old_files_or_say_everything_is_current() -> Result<()> {
    let fixture = Fixture::new();
    let host = &fixture.server;
    crate::tests::three_records(host)?;
    host.install(&registry::path(2), Some("test-content"))?;
    for id in [1, 3] {
        fixture.process(
            id,
            &format!("{SLICE}/app-{id}-web.service"),
            &["/usr/sbin/php-fpm8.4 (deleted)"],
        );
    }
    host.mains
        .set("MainPID=1\nId=app-1-web.service\n\nMainPID=3\nId=app-3-web.service\n");
    let status = fixture.updates().report()?;
    assert_eq!(
        status.old_files.iter().filter_map(|old| old.site).collect::<Vec<_>>(),
        [1, 3]
    );
    let text = serde_json::to_string(&status)?;
    assert!(text.contains("site 2") && text.contains("2.json") && !text.contains("test-content"));
    keep("updates-status.damaged", &status);
    fixture.process(
        2,
        &format!("{SLICE}/app-2-web.service"),
        &["/usr/sbin/php-fpm8.4 (deleted)"],
    );
    host.mains.set("MainPID=2\nId=app-2-web.service\n");
    assert!(fixture.updates().report().unwrap_err().to_string().contains("2.json"));
    crate::tests::three_records(host)?;
    host.install(&registry::arrival_path(2), Some("{"))?;
    let status = fixture.updates().report()?;
    assert_eq!(status.old_files[0].site, Some(2));
    assert!(status.record_errors[0].contains("2.arrival"));
    Ok(())
}
