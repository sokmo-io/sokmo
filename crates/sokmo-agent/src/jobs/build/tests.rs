use std::collections::{BTreeMap, VecDeque};
use std::fs::Permissions;
use std::time::SystemTime;

use sokmo_engine::Runtime;
use sokmo_engine::agent::SiteSpec;
use sokmo_engine::build::{ComposerVersions, INSTALL, Packages};
use sokmo_engine::job::{JobRequest, JobState, JobStep, JobWork};

use super::super::{Jobs, Lane};
use super::kept::keep_newest;
use super::sandbox::{Sandbox, Step};
use super::*;
use crate::host::Room;
use crate::listen::{self, Hear};
use crate::registry::Record;

mod frontend;
mod installed;
mod node;
mod really;
mod small;

const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";
const GIB: u64 = 1024 * MIB;
const SIGN_IN: &str = r#"{"github-oauth":{"github.com":"planted-token"}}"#;

/// What one step does, for a shell in the folder of the app.
type Act = &'static str;

/// A server where every step is a small script in the real folders.
struct Machine {
    dir: tempfile::TempDir,
    calls: RefCell<Vec<String>>,
    inputs: RefCell<Vec<String>>,
    steps: RefCell<VecDeque<Act>>,
    room: Cell<Room>,
    meminfo: Cell<&'static str>,
    events: Cell<&'static str>,
    /// What getcomposer.org offers, and which of its addresses give no answer.
    stable: RefCell<Vec<&'static str>>,
    silent: Cell<&'static [&'static str]>,
    /// What the last look for a newer Composer had written when it asked.
    look: RefCell<Vec<u8>>,
    /// The text answer of the address with this end never stops.
    endless: Cell<Option<&'static str>>,
    /// The bytes that Composer's address gives.
    phar: RefCell<Vec<u8>>,
    published: RefCell<Option<String>>,
    stops: Cell<bool>,
    /// The user of builds, as `getent` tells it.
    user: RefCell<String>,
    /// The mark of that user.
    mark: RefCell<Option<String>>,
    /// The sites that are registered.
    sites: RefCell<Vec<u64>>,
    damage: Cell<Option<&'static str>>,
    /// The user of those sites, and their database when that has another name.
    named: Cell<(&'static str, Option<&'static str>)>,
    /// Another command removes the packages of this site while a build cleans up.
    leaves: Cell<Option<u64>>,
    /// The site that is being removed.
    removing: Cell<Option<u64>>,
    /// systemd does not stop the slice.
    stuck: Cell<bool>,
    /// How saving the versions of Composer goes wrong, and the file of the job at that moment.
    save: Cell<Save>,
    nodejs: node::Site,
    told: RefCell<Vec<u8>>,
    /// The scripts of the steps run as they are, for this app.
    app: Cell<bool>,
    real: really::App,
}

#[derive(Clone, Copy, PartialEq)]
enum Save {
    Works,
    Fails,
    /// The new file is in its place, and then its folder cannot be written to the disk.
    FailsAfter,
    /// curl gets Composer, and has no room to write it.
    NoRoom,
}

const USER_LINE: &str = "sokmo-build:x:990:990:sokmo-build-1f2e:/nonexistent:/usr/sbin/nologin\n";
const OTHER_LINE: &str = "sokmo-build:x:990:990::/nonexistent:/usr/sbin/nologin\n";
const MARK: &str = "990:sokmo-build-1f2e";
const PLENTY: &str = "MemTotal: 4000000 kB\nMemAvailable: 3000000 kB\nSwapFree: 1000000 kB\n";
/// Each step of a good build. Packing gives `out` back beside `app`.
const GOOD: [Act; 4] = [
    "echo 4 files; echo code > artisan",
    "echo Installing; mkdir -p vendor; echo kept > ../../../packages/7/kept.zip",
    "echo Discovering",
    "printf release > ../out/release.tar.gz; echo PHP 8.5.14",
];

impl Machine {
    fn record(&self, id: u64) -> Record {
        let (user, database) = self.named.get();
        Record {
            site: SiteSpec {
                user: Some(user.into()),
                database: database.map(Into::into),
                slug: if id == 7 { "shop".into() } else { format!("shop-{id}") },
                runtime: Some(Runtime::Php),
                php: Some(PhpVersion::V8_5),
                owner: format!("owner-{id}"),
                ..crate::tests::spec(id)
            },
            user: user.into(),
            uid: 1007,
            installed: BTreeMap::new(),
            coming: BTreeMap::new(),
            asleep: false,
        }
    }

    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["jobs", "work", "packages", "installed", "ready", "composer"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        Self {
            dir,
            calls: RefCell::default(),
            inputs: RefCell::default(),
            steps: RefCell::new(GOOD.into()),
            room: Cell::new(Room {
                size: 100 * GIB,
                free: 50 * GIB,
                files: Some(1_000_000),
            }),
            meminfo: Cell::new(PLENTY),
            events: Cell::new("oom 0\noom_kill 0\n"),
            stable: RefCell::new(vec!["2.2.34", "2.11.4", "2.9.10", "3.0.0"]),
            silent: Cell::default(),
            look: RefCell::default(),
            endless: Cell::default(),
            phar: RefCell::new(b"phar".to_vec()),
            published: RefCell::default(),
            stops: Cell::default(),
            user: RefCell::new(USER_LINE.into()),
            mark: RefCell::new(Some(MARK.into())),
            sites: RefCell::new(vec![7]),
            damage: Cell::default(),
            named: Cell::new(("shop", None)),
            leaves: Cell::default(),
            removing: Cell::default(),
            stuck: Cell::default(),
            save: Cell::new(Save::Works),
            nodejs: node::Site::default(),
            told: RefCell::default(),
            app: Cell::default(),
            real: really::App::default(),
        }
    }

    fn jobs(&self) -> Jobs<'_, Self> {
        Jobs {
            host: self,
            lane: Lane::Builds,
            dir: self.dir.path().join("jobs"),
            pipes: self.dir.path().join("pipes"),
            lock: self.dir.path().join("lock"),
        }
    }

    fn sandbox(&self) -> Sandbox {
        Sandbox::open(self, 990, format!("sokmo-build-{ID}.service"), (600, 0), 1024).unwrap()
    }

    fn request(&self, edit: impl FnOnce(&mut BuildWork)) -> (JobRequest, BuildWork) {
        let mut work = BuildWork {
            site: 7,
            owner: "owner-7".into(),
            code: "https://codeload.example.com/acme/shop?token=planted-address".into(),
            sign_in: None,
            install: None,
            used_mib: None,
            frontend: None,
            fresh: false,
        };
        edit(&mut work);
        let request = JobRequest {
            id: ID.into(),
            work: JobWork::Build(work.clone()),
            limits: JobLimits::BUILD,
        };
        (request, work)
    }

    fn build(&self, edit: impl FnOnce(&mut BuildWork)) -> JobStatus {
        let (request, work) = self.request(edit);
        // As `start` does, before the unit.
        for folder in ["node", "frontend"] {
            if work.frontend.is_some() && !self.dir.path().join(folder).exists() {
                fs::create_dir(self.dir.path().join(folder)).unwrap();
            }
        }
        keep(self, self.dir.path(), &work).unwrap();
        let jobs = self.jobs();
        let mut status = super::super::restore::tests::status(ID);
        status.kind = request.work.kind();
        jobs.write(&mut status).unwrap();
        let problem = jobs.build(&request).run(&mut status, &work).unwrap();
        let state = if problem.is_some() {
            JobState::Failed
        } else {
            JobState::Succeeded
        };
        jobs.end(&mut status, state, problem).unwrap();
        status
    }

    fn log(&self) -> Vec<String> {
        let part = log::read(&self.dir.path().join(format!("jobs/{ID}.log")), 0).unwrap();
        part.lines.into_iter().map(|line| line.text).collect()
    }

    fn left(&self, folder: &str) -> Vec<String> {
        self.names(self.dir.path().join(folder).to_str().unwrap()).unwrap()
    }

    /// The arguments of each step.
    fn units(&self) -> Vec<String> {
        let calls = self.calls.borrow();
        let steps = calls.iter().filter(|call| call.starts_with(SYSTEMD_RUN));
        steps.cloned().collect()
    }
}

impl Host for Machine {
    fn lock_dir(&self) -> PathBuf {
        self.dir.path().into()
    }

    fn names(&self, folder: &str) -> Result<Vec<String>> {
        if folder == crate::registry::DIR {
            return Ok(self.sites.borrow().iter().map(|id| format!("{id}.json")).collect());
        }
        crate::host::System.names(folder)
    }

    fn records(&self) -> Result<Vec<Record>> {
        if let Some(site) = self.leaves.get() {
            fs::remove_dir_all(self.dir.path().join(format!("packages/{site}")))?;
        }
        self.sites
            .borrow()
            .iter()
            .map(|id| crate::registry::one(self, *id)?.context("Missing site"))
            .collect()
    }

    fn exists(&self, path: &str) -> Result<bool> {
        let removing = self.removing.get().map(crate::registry::removing);
        Ok((path == "/usr/bin/xz" && self.nodejs.xz.get()) || removing.as_deref() == Some(path))
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        if path == sandbox::MARK {
            self.mark.replace(Some(String::from_utf8(data.to_vec()).unwrap()));
            return Ok(());
        }
        assert!(path.ends_with("/composer/versions.json"), "{path}");
        let job = self.dir.path().join(format!("jobs/{ID}.json"));
        self.told.replace(fs::read(job).unwrap_or_default());
        ensure!(self.save.get() != Save::Fails, "No space left on device");
        fs::write(path, data)?;
        ensure!(self.save.get() != Save::FailsAfter, "Input/output error");
        Ok(())
    }

    /// A step changes it with a file of its own, in MiB.
    fn room(&self, _: &str) -> Result<Room> {
        self.real.room(self.dir.path(), self.room.get())
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        if let Some(id) = path
            .strip_prefix("/var/lib/sokmo/sites/")
            .and_then(|name| name.strip_suffix(".json"))
        {
            let id = id.parse()?;
            if !self.sites.borrow().contains(&id) {
                return Ok(None);
            }
            let mut value = serde_json::to_value(self.record(id))?;
            if id == 2
                && let Some(field) = self.damage.get()
            {
                value["site"][field] = "test-content!".into();
            }
            return Ok(Some(value.to_string()));
        }
        if path == "/proc/self/cgroup" {
            return Ok(Some(format!("0::/system.slice/sokmo-build-{ID}.service\n")));
        }
        if path == sandbox::MARK {
            return Ok(self.mark.borrow().clone());
        }
        Ok(match path.strip_prefix(GROUP) {
            // A step says with this file that the kernel ended it.
            Some("/memory.events") if self.dir.path().join("killed").exists() => Some("oom 1\noom_kill 1\n".into()),
            Some("/memory.events") => Some(self.events.get().into()),
            Some("/memory.current") => Some(format!("{}\n", 300 * MIB)),
            Some("/memory.stat") => Some(format!("anon 1\ninactive_file {}\nactive_file {MIB}\n", 99 * MIB)),
            Some("/memory.swap.current") => Some(format!("{}\n", 10 * MIB)),
            _ => None,
        })
    }

    fn work(&self, program: &str, args: &[&str], input: &[u8], hear: Hear) -> Result<Option<i32>> {
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        self.inputs
            .borrow_mut()
            .push(String::from_utf8(input.to_vec()).unwrap());
        if let Some(code) = self.refused(&format!("{program} {}", args.join(" ")))? {
            return Ok(Some(code));
        }
        if self.app.get() {
            return self.run_really(args, input, hear);
        }
        let act = self.steps.borrow_mut().pop_front().unwrap();
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args(["-c", act])
            .current_dir(self.dir.path().join("work").join(ID).join("app"));
        let clean = sokmo_engine::job::readable_line;
        let (status, _) = listen::run_with(&mut command, input, Duration::from_millis(20), clean, hear)?;
        Ok(status.code())
    }

    fn short(&self, program: &str, args: &[&str], most: u64) -> Result<String> {
        let answer = self.run(program, args, &[], &[0])?;
        let endless = self
            .endless
            .get()
            .is_some_and(|end| args.last().unwrap().ends_with(end));
        let script = if endless { "exec yes" } else { "printf %s \"$1\"" };
        let mut command = std::process::Command::new("/bin/sh");
        host::short(command.args(["-c", script, "sh", &answer]), most)
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        if !input.is_empty() {
            self.inputs
                .borrow_mut()
                .push(String::from_utf8(input.to_vec()).unwrap());
        }
        if program == "/usr/bin/chown" {
            self.refused(&format!("{program} {}", args.join(" ")))?;
        }
        if args == ["stop", SLICE] {
            // The kernel counts for the group, which goes with it.
            let _ = fs::remove_file(self.dir.path().join("killed"));
        }
        Ok(match (program, args[0]) {
            ("/usr/bin/getent", _) => self.user.borrow().clone(),
            ("/usr/sbin/useradd", _) => {
                let comment = args.iter().position(|arg| *arg == "--comment").unwrap();
                // Its mark stands before it does.
                assert_eq!(self.mark.borrow().as_deref(), Some(args[comment + 1]));
                self.user
                    .replace(USER_LINE.replace("sokmo-build-1f2e", args[comment + 1]));
                String::new()
            }
            ("/usr/bin/cat", "/etc/resolv.conf") => "# stub\nnameserver 127.0.0.53\noptions edns0\n".into(),
            ("/usr/bin/cat", "/proc/meminfo") => self.meminfo.get().into(),
            (SYSTEMCTL, "is-system-running") => if self.stops.get() { "stopping" } else { "running" }.into(),
            (SYSTEMCTL, "stop") if self.stuck.get() => anyhow::bail!("Failed to stop"),
            (SYSTEMCTL, _) | ("/usr/sbin/nft" | "/usr/bin/chown", _) => String::new(),
            ("/usr/bin/curl", _) if args.last().unwrap().starts_with("https://nodejs.org/") => {
                self.nodejs.answer(args, allowed)?
            }
            ("/usr/bin/tar", _) => node::really(program, args)?,
            ("/usr/bin/sync", _) => String::new(),
            ("/usr/bin/curl", _) => {
                let address = args.last().unwrap();
                let look = fs::read(self.dir.path().join("composer/look.json"));
                self.look.replace(look.unwrap_or_default());
                let silent = self.silent.get().iter().any(|end| address.ends_with(end));
                ensure!(!silent, "/usr/bin/curl failed (exit status: 28)");
                if address.ends_with("/versions") {
                    let stable = self.stable.borrow();
                    let stable: Vec<_> = stable.iter().map(|v| serde_json::json!({ "version": v })).collect();
                    serde_json::json!({ "stable": stable, "preview": [{ "version": "2.99.0" }] }).to_string()
                } else if address.ends_with(".sha256sum") {
                    let real = Sha256::digest(&*self.phar.borrow());
                    let real: String = real.iter().map(|byte| format!("{byte:02x}")).collect();
                    let sum = self.published.borrow().clone().unwrap_or(real);
                    format!("{sum}  composer.phar\n")
                } else {
                    let at = args.iter().position(|arg| *arg == "--output").unwrap();
                    let full = self.save.get() == Save::NoRoom;
                    let written = self.phar.borrow().len() / if full { 2 } else { 1 };
                    fs::write(args[at + 1], &self.phar.borrow()[..written])?;
                    // 23 is what curl says when it cannot write.
                    ensure!(!full || allowed.contains(&23), "/usr/bin/curl failed (exit status: 23)");
                    let _ = fs::rename(
                        self.dir.path().join("free-after-composer"),
                        self.dir.path().join("free"),
                    );
                    let asked = args.windows(2).any(|pair| pair == ["--write-out", "%{exitcode}"]);
                    match (asked, full) {
                        (false, _) => "",
                        (true, false) => "0",
                        (true, true) => "23",
                    }
                    .into()
                }
            }
            _ => anyhow::bail!("unexpected {program} {args:?}"),
        })
    }
}

#[test]
fn a_good_build_leaves_a_checked_release_the_kept_packages_and_nothing_else() {
    let machine = Machine::new();
    let status = machine.build(|_| {});
    assert_eq!(
        (status.state, status.problem),
        (JobState::Succeeded, None),
        "{:?}",
        machine.log()
    );
    let log = machine.dir.path().join(format!("jobs/{ID}.log"));
    crate::kept_answers::keep("build-log", &log::read(&log, 0).unwrap());
    let answer = sokmo_engine::job::JobAnswer::Job(status.clone());
    crate::kept_answers::keep("build-status", &answer);
    let report = status.build.unwrap();
    let release = report.release.unwrap();
    assert_eq!(release.bytes, 7);
    let path = machine.dir.path().join("ready").join(ID).join(RELEASE);
    assert_eq!(sha256(&path).unwrap(), release.sha256);
    assert_eq!(
        (report.php.as_deref(), report.composer.as_deref()),
        (Some("8.5.14"), Some("2.11.4"))
    );
    assert_eq!(
        report.steps.iter().map(|step| step.step).collect::<Vec<_>>(),
        [
            JobStep::GettingCode,
            JobStep::InstallingPackages,
            JobStep::PreparingApp,
            JobStep::PackingRelease
        ]
    );
    assert!(machine.left("work").is_empty());
    assert_eq!(machine.left("packages/7"), ["kept.zip"]);
    assert_eq!(
        machine.log(),
        [
            "4 files",
            "Composer 2.11.4, PHP 8.5",
            Packages::Unclear.message(),
            "Installing",
            &format!("$ {INSTALL}"),
            "Discovering",
            "PHP 8.5.14",
            "The release has 0 KB."
        ]
    );

    drop_release(machine.dir.path(), ID).unwrap();
    drop_release(machine.dir.path(), ID).unwrap();
    assert!(machine.left("ready").is_empty());
    forget(machine.dir.path(), 7).unwrap();
    forget(machine.dir.path(), 7).unwrap();
    assert!(machine.left("packages").is_empty());
}

#[test]
fn the_sign_in_reaches_only_the_download_of_packages_and_never_the_log() {
    let machine = Machine::new();
    machine.steps.replace(
        [
            GOOD[0],
            // A package source can say it back, also with colours in it.
            r"read -r auth; echo $auth; printf 'x planted-\033[31mtoken y\n'",
            "cat",
            GOOD[3],
        ]
        .into(),
    );
    let status = machine.build(|work| {
        work.sign_in = Some(SIGN_IN.into());
        // A line can begin like another one.
        work.install = Some("composer install\nphp artisan\nphp artisan app:warm --key=planted-key".into());
    });
    assert_eq!(status.problem, None);
    let inputs = machine.inputs.borrow();
    let having = |word: &str| inputs.iter().filter(|input| input.contains(word)).count();
    // nft, the code, the packages, the command and nothing for packing.
    assert_eq!(
        (inputs.len(), having("planted-token"), having("planted-address")),
        (5, 1, 1)
    );
    assert!(inputs[2].contains("planted-token") && inputs[1].contains("planted-address"));
    let log = machine.log().join("\n");
    assert!(
        !log.contains("planted-token") && !log.contains("planted-address"),
        "{log}"
    );
    assert!(log.contains("[hidden]"), "{log}");
    // Here the command prints itself, as a shell does with a line that it cannot read.
    assert!(log.contains("Running your install command"), "{log}");
    assert!(
        !log.contains("planted-key") && !log.contains("composer install"),
        "{log}"
    );
    for call in machine.calls.borrow().iter() {
        assert!(!call.contains("planted"), "{call}");
    }
    let kept = fs::read_to_string(machine.dir.path().join(format!("jobs/{ID}.json"))).unwrap();
    assert!(!kept.contains("planted"), "{kept}");
}

#[test]
fn a_step_sees_only_what_is_on_its_list() {
    let machine = Machine::new();
    machine
        .steps
        .replace([GOOD[0], "mkdir -p ../../../packages/7/files", GOOD[2], GOOD[3]].into());
    machine.build(|_| {});
    let units = machine.units();
    assert_eq!(units.len(), 4);
    let root = machine.dir.path().display().to_string();
    for unit in &units {
        for line in [
            "--uid=sokmo-build",
            "--slice=sokmobuilds.slice",
            &format!("--property=BindsTo=sokmo-build-{ID}.service"),
            "--property=ProtectSystem=strict",
            "--property=TemporaryFileSystem=/var:ro /run:ro /etc:ro",
            "--property=NoNewPrivileges=yes",
            "--property=CapabilityBoundingSet= ",
            "--property=RestrictAddressFamilies=AF_INET AF_INET6 AF_NETLINK",
            // `SocketBindDeny=` does nothing on Ubuntu 24.04, and io_uring goes past every filter.
            "--property=SystemCallFilter=~bind listen io_uring_setup",
            "--property=OOMScoreAdjust=1000",
            "--property=IPAddressAllow=127.0.0.53",
            "169.254.0.0/16",
        ] {
            assert!(unit.contains(line), "{line}: {unit}");
        }
        for never in ["/home/", "sites", "/etc/sokmo", "/run/", "authorized_keys"] {
            assert!(!unit.contains(never), "{never}: {unit}");
        }
    }
    let kept = format!("{root}/packages/7:/var/build/packages");
    let sees = |at: usize, text: &str| units[at].contains(text);
    assert!(!sees(0, "packages") && !sees(0, "composer.phar"));
    assert!(sees(1, &format!("BindPaths={kept}")));
    // The app's own scripts can read the packages, and cannot change them for the next build.
    assert!(sees(
        2,
        &format!("BindReadOnlyPaths={root}/packages/7/files:/var/build/packages/files")
    ));
    assert!(!sees(2, &kept) && sees(2, "COMPOSER_CACHE_READ_ONLY=1"));
    assert!(!sees(3, "BindPaths=/var/build/packages"));
}

#[test]
fn a_folder_of_extensions_that_is_not_there_stops_no_step() {
    // The server can load all of them itself, or hold them back. Then the site has no folder.
    let machine = Machine::new();
    let mut step = Step::default();
    step.php(PhpVersion::V8_5, Some("/etc/sokmo/php/shop"));
    let args = step.args(&machine.sandbox()).join(" ");
    assert!(
        args.contains("BindReadOnlyPaths=-/etc/sokmo/php/shop:/etc/sokmo/php/shop"),
        "{args}"
    );
    // Without PHP itself, a build has no sense.
    assert!(args.contains("BindReadOnlyPaths=/etc/php/8.5/cli:"), "{args}");
}

#[test]
fn the_packed_release_moves_and_never_takes_its_room_twice() {
    let machine = Machine::new();
    machine.steps.borrow_mut()[3] =
        "printf release > ../out/release.tar.gz; ls -i ../out/release.tar.gz; echo PHP 8.5.14";
    let status = machine.build(|_| {});
    assert_eq!(status.problem, None);
    let ready = machine.dir.path().join("ready").join(ID).join(RELEASE);
    let about = fs::metadata(&ready).unwrap();
    let same = format!("{} ", std::os::unix::fs::MetadataExt::ino(&about));
    let log = machine.log();
    assert!(log.iter().any(|line| line.trim_start().starts_with(&same)), "{log:?}");
    // The user of builds made it, and nobody but root reads it from here on.
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&about.permissions()) & 0o777,
        0o600
    );
    let owner = format!(
        "/usr/bin/chown --no-dereference root:root -- {}/work/{ID}/out/{RELEASE}",
        machine.dir.path().display()
    );
    assert!(machine.calls.borrow().contains(&owner), "{:?}", machine.calls.borrow());

    // Only a file, and never what a link leads to.
    let machine = Machine::new();
    machine.steps.borrow_mut()[3] = "ln -s /etc/hosts ../out/release.tar.gz; echo PHP 8.5.14";
    let request = machine.request(|_| {});
    keep(&machine, machine.dir.path(), &request.1).unwrap();
    let jobs = machine.jobs();
    let mut status = super::super::restore::tests::status(ID);
    assert!(jobs.build(&request.0).run(&mut status, &request.1).is_err());
    assert!(machine.left("ready").is_empty() || machine.left(&format!("ready/{ID}")).is_empty());
}

#[test]
fn only_the_user_that_the_agent_made_builds() {
    let machine = Machine::new();
    assert_eq!(sandbox::user(&machine).unwrap(), 990);
    let refused = |user: &str, mark: Option<&str>| {
        machine.user.replace(user.into());
        machine.mark.replace(mark.map(Into::into));
        for error in [sandbox::make_user(&machine), sandbox::user(&machine).map(drop)] {
            assert_eq!(
                error.unwrap_err().to_string(),
                "This server has a user sokmo-build that Sokmo did not make. Rename or remove it, then build again.",
                "{user} {mark:?}"
            );
        }
        // A number in the mark would let the agent's removal take that user with it.
        assert_eq!(machine.mark.borrow().as_deref(), mark);
    };
    // Somebody else's, however much it looks like ours. Also one that came after a cut before `useradd`.
    let other = "sokmo-build:x:1050:1050:Builds:/nonexistent:/usr/sbin/nologin\n";
    for mark in [
        None,
        Some("991:sokmo-build-1f2e"),
        Some("1050:sokmo-build-1f2e"),
        Some("sokmo-build-1f2e"),
    ] {
        refused(other, mark);
    }
    refused(USER_LINE, Some("991:sokmo-build-1f2e"));
    refused(
        &USER_LINE.replace("/nonexistent", "/home/sokmo-build"),
        Some("sokmo-build-1f2e"),
    );
    refused(&USER_LINE.replace("nologin", "bash"), Some(MARK));

    // The first build makes it, also after one that is gone. A cut can come before the user or before its number.
    for (user, mark) in [
        ("", None),
        ("", Some(MARK)),
        ("", Some("sokmo-build-1f2e")),
        (USER_LINE, Some("sokmo-build-1f2e")),
    ] {
        machine.user.replace(user.into());
        machine.mark.replace(mark.map(Into::into));
        sandbox::make_user(&machine).unwrap();
        assert_eq!(sandbox::user(&machine).unwrap(), 990);
        let identity = machine.user.borrow().split(':').nth(4).unwrap().to_owned();
        assert_eq!(
            machine.mark.borrow().as_deref(),
            Some(format!("990:{identity}").as_str())
        );
    }
}

#[test]
fn a_site_that_has_the_name_already_keeps_it_and_this_server_does_not_build() {
    let machine = Machine::new();
    machine.user.replace(String::new());
    machine.mark.replace(None);
    for named in [("sokmo-build", Some("shop")), ("shop", Some("sokmo-build"))] {
        machine.named.set(named);
        let error = prepare(&machine, machine.dir.path(), false).unwrap_err().to_string();
        assert!(
            error.starts_with("A site on this server has the name sokmo-build"),
            "{error}"
        );
        // With a user of that name, the next change of such a site would be refused.
        assert!(machine.mark.borrow().is_none() && machine.calls.borrow().is_empty());
    }
    machine.named.set(("shop", None));
    sandbox::make_user(&machine).unwrap();
}

#[test]
fn removing_the_agent_takes_only_its_own_user_of_builds() {
    let machine = Machine::new();
    let root = machine.dir.path();
    let folder = root.display().to_string();
    fs::create_dir_all(root.join("var/lib/sokmo/builds")).unwrap();
    // An older site can have this name, and its user this mark.
    let site = root.join("var/lib/sokmo/account.sokmo-build");
    fs::write(&site, "owner-7:990").unwrap();
    let mark = root.join("var/lib/sokmo/build-user");
    let mut postrm = include_str!("../../../debian/postrm").to_owned();
    for part in ["/etc/", "/run/", "/usr/lib/", "/var/lib/sokmo/"] {
        postrm = postrm.replace(part, &format!("{folder}{part}"));
    }
    for (user, known, goes) in [
        (USER_LINE, None, ""),
        (USER_LINE, Some("991:sokmo-build-1f2e"), ""),
        (USER_LINE, Some("990:sokmo-build-3a4b"), ""),
        (USER_LINE, Some("sokmo-build-3a4b"), ""),
        ("", Some(MARK), ""),
        ("", Some("sokmo-build-1f2e"), ""),
        (USER_LINE, Some(MARK), "userdel sokmo-build\n"),
        // The agent was cut off before it knew the number.
        (USER_LINE, Some("sokmo-build-1f2e"), "userdel sokmo-build\n"),
        // A damaged mark, and a user of somebody else that has the same in its comment.
        (OTHER_LINE, Some("\n"), ""),
        (OTHER_LINE, Some("990:"), ""),
        (&OTHER_LINE.replace("::", ":sokmo-build-:"), Some("sokmo-build-"), ""),
        (&OTHER_LINE.replace("::", ":Builds:"), Some("Builds"), ""),
    ] {
        if let Some(known) = known {
            fs::write(&mark, known).unwrap();
        }
        let script = format!(
            "nft() {{ :; }}\nsystemctl() {{ return 1; }}\nuserdel() {{ echo \"userdel $*\"; }}\n\
             getent() {{ printf '%s' '{user}'; }}\n{postrm}"
        );
        let ran = std::process::Command::new("sh")
            .args(["-c", &script, "postrm", "purge"])
            .output()
            .unwrap();
        assert!(ran.status.success(), "{ran:?}");
        assert_eq!(String::from_utf8(ran.stdout).unwrap(), goes, "{user} {known:?}");
        assert!(!mark.exists() && !root.join("var/lib/sokmo/builds").exists());
        assert_eq!(fs::read_to_string(&site).unwrap(), "owner-7:990");
    }
}

#[test]
fn a_site_that_goes_while_its_build_starts_leaves_no_packages() {
    let machine = Machine::new();
    let root = machine.dir.path();
    let work = machine.request(|_| {}).1;
    keep(&machine, root, &work).unwrap();
    assert_eq!(machine.left("packages"), ["7"]);

    // The site is removed after the build began, and before it used its packages.
    machine.sites.take();
    forget(root, 7).unwrap();
    assert!(keep(&machine, root, &work).is_err());
    machine.sites.replace(vec![7]);
    let request = machine.request(|_| {});
    let mut status = super::super::restore::tests::status(ID);
    let problem = machine.jobs().build(&request.0).run(&mut status, &work).unwrap();
    assert_eq!(problem, Some(JobProblem::SiteChanged));
    assert!(machine.left("packages").is_empty() && machine.units().is_empty());

    // What is left of a site from before goes with the next build of any other.
    fs::create_dir(root.join("packages/7")).unwrap();
    fs::create_dir(root.join("packages/8")).unwrap();
    tidy(&machine, root).unwrap();
    assert_eq!(machine.left("packages"), ["7"]);
}

/// The removal lets go of the locks while the site stops, and its record is still there.
#[test]
fn a_site_that_is_being_removed_gets_no_build() {
    let machine = Machine::new();
    let root = machine.dir.path();
    let (request, work) = machine.request(|_| {});
    machine.removing.set(Some(8));
    known(&machine, &work).unwrap();
    machine.removing.set(Some(7));
    assert!(known(&machine, &work).is_err());
    // As the removal began after the first look.
    assert!(keep(&machine, root, &work).is_err());
    assert!(machine.left("packages").is_empty());
    let mut status = super::super::restore::tests::status(ID);
    let problem = machine.jobs().build(&request).run(&mut status, &work).unwrap();
    assert_eq!(problem, Some(JobProblem::SiteChanged));
    assert!(machine.left("ready").is_empty() && machine.units().is_empty());
}

#[test]
fn a_site_that_goes_while_another_one_is_built_costs_that_build_nothing() {
    let machine = Machine::new();
    let root = machine.dir.path();
    machine.sites.replace(vec![7, 8]);
    for file in ["packages/7/kept.zip", "packages/8/files/kept.zip"] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::write(root.join(file), "kept").unwrap();
    }
    machine.leaves.set(Some(8));
    tidy(&machine, root).unwrap();
    assert_eq!(machine.left("packages/7"), ["kept.zip"]);

    // Whatever else goes wrong with the kept packages, the release is made.
    let machine = Machine::new();
    machine.steps.borrow_mut()[3] = "printf release > ../out/release.tar.gz; rm -r ../../../packages/7; echo > ../../../packages/7; echo PHP 8.5.14";
    assert_eq!(machine.build(|_| {}).state, JobState::Succeeded);
    assert_eq!(machine.left("ready"), [ID]);
    let log = machine.log();
    assert!(
        log.last()
            .unwrap()
            .starts_with("Could not clean up the kept packages: "),
        "{log:?}"
    );

    // The code and what still runs take the room that the deploy needs, so nothing ends well with them there.
    let machine = Machine::new();
    let jobs = machine.jobs();
    let mut status = super::super::restore::tests::status(ID);
    status.kind = sokmo_engine::job::JobKind::Build;
    jobs.write(&mut status).unwrap();
    machine.stuck.set(true);
    assert!(jobs.end(&mut status, JobState::Succeeded, None).is_err());
    assert_eq!(jobs.read(ID).unwrap().unwrap().state, JobState::Running);
}

#[test]
fn a_build_that_is_killed_before_its_first_step_leaves_no_group() {
    let machine = Machine::new();
    machine.sandbox();
    let calls = machine.calls.borrow();
    let at = |what: &str| {
        let call = format!("{SYSTEMCTL} {what}");
        calls.iter().position(|other| other.starts_with(&call)).unwrap()
    };
    // systemd makes the group for a setting too, and `stop` removes it only from a slice that ran.
    assert!(at(&format!("start {SLICE}")) < at(&format!("set-property --runtime {SLICE}")));
}

#[test]
fn a_build_has_a_name_that_no_other_job_has() {
    let machine = Machine::new();
    let request = machine.request(|_| {}).0;
    let args = super::super::unit_args(&request, machine.dir.path());
    assert!(args.contains(&format!("--unit=sokmo-build-{ID}.service")), "{args:?}");
}

#[test]
fn the_steps_are_those_of_the_workflow_in_its_order() {
    let workflow = include_str!("../../../../../ops/github-actions/deploy-php.yml");
    let plain = |text: &str| -> String { text.split_whitespace().collect::<Vec<_>>().join(" ") };
    let workflow = plain(workflow);
    let download = DOWNLOAD.split_once("exec ").unwrap().1;
    let (first, second) = (workflow.find(download).unwrap(), workflow.find(INSTALL).unwrap());
    assert!(first < second);
    // Every line that checks and packs, but for the messages and the place of the file.
    let mut at = second;
    for line in [
        "for file in artisan public/index.php vendor/autoload.php; do",
        "if ls vite.config.* >/dev/null 2>&1; then",
        "test -f public/build/manifest.json || test -f public/build/.vite/manifest.json ||",
        "rm -f public/hot",
        "mkdir -p bootstrap/cache",
        "rm -f bootstrap/cache/config.php bootstrap/cache/events.php bootstrap/cache/routes-*.php",
        "if [ -L public/storage ]; then rm public/storage; fi",
        "php -r 'echo \"PHP \", PHP_MAJOR_VERSION, \".\", PHP_MINOR_VERSION, \".\", PHP_RELEASE_VERSION, \"\\n\";' \
         > .sokmo-built-with",
        "find . -mindepth 1 -maxdepth 1 ! -name .git ! -name .github ! -name node_modules ! -name storage \\ \
         ! -name .env ! -name '.env.*' ! -name auth.json -print0 |",
    ] {
        assert!(plain(PACK).contains(line), "{line}");
        at += workflow[at..]
            .find(line)
            .unwrap_or_else(|| panic!("not in the workflow or out of order: {line}"));
    }
}

#[test]
fn without_room_nothing_begins_and_the_answer_has_the_numbers() {
    let machine = Machine::new();
    let room = machine.room.get();
    // A tenth of 100 GB is more than stays free at most, which is 5 GB.
    machine.room.set(Room { free: 5 * GIB, ..room });
    let status = machine.build(|_| {});
    assert_eq!(status.problem, Some(JobProblem::DiskSpace));
    let space = status.space.unwrap();
    assert_eq!((space.free, space.needed), (5 * GIB, 5 * GIB + DISK_NEEDED));
    machine.room.set(Room {
        files: Some(100),
        ..room
    });
    let status = machine.build(|_| {});
    // Bytes are not what is missing.
    assert_eq!((status.problem, status.space), (Some(JobProblem::DiskFiles), None));
    assert_eq!(
        machine.log(),
        ["The disk can take 100 more files, and a build needs 50000."]
    );

    machine.room.set(room);
    machine.meminfo.set("MemAvailable: 409600 kB\nSwapFree: 0 kB\n");
    let status = machine.build(|work| work.used_mib = Some(340));
    assert_eq!(status.problem, Some(JobProblem::ServerMemory));
    let report = status.build.unwrap();
    assert_eq!((report.free_mib, report.needed_mib), (Some(300), Some(340)));
    assert!(machine.units().is_empty() && machine.left("packages/7").is_empty());
    // A server of 1 GB builds a small app: it has 300 MB, and the last build used less.
    assert_eq!(machine.build(|work| work.used_mib = Some(130)).problem, None);
    assert!(machine.units()[0].contains("--property=MemoryMax=300M --property=MemorySwapMax=0M"));
}

#[test]
fn memory_on_the_disk_only_fills_up_to_the_limit() {
    let machine = Machine::new();
    machine.meminfo.set("MemAvailable: 409600 kB\nSwapFree: 1048576 kB\n");
    assert_eq!(machine.build(|work| work.used_mib = Some(500)).problem, None);
    assert!(machine.units()[0].contains("--property=MemoryMax=300M --property=MemorySwapMax=300M"));
    // With almost no real memory, the disk would do all the work.
    machine.meminfo.set("MemAvailable: 122880 kB\nSwapFree: 4194304 kB\n");
    assert_eq!(machine.build(|_| {}).problem, Some(JobProblem::ServerMemory));
}

#[test]
fn the_reason_of_a_failure_is_the_one_that_is_known() {
    let fails = |at: usize, act: Act, events: &'static str| {
        let machine = Machine::new();
        machine.events.set(events);
        machine.steps.borrow_mut()[at] = act;
        let status = machine.build(|_| {});
        assert_eq!(status.state, JobState::Failed);
        assert!(machine.left("work").is_empty() && machine.left("ready").is_empty());
        (status.problem.unwrap(), status.missing)
    };
    let quiet = "oom 0\noom_kill 0\n";
    let reason = |at, act| fails(at, act, quiet).0;
    assert_eq!(reason(0, "exit 120"), JobProblem::CodeRefused);
    assert_eq!(reason(0, "exit 126"), JobProblem::NotLaravel);
    assert_eq!(reason(0, "kill -9 $$"), JobProblem::CodeFailed);
    assert_eq!(reason(1, "exit 4"), JobProblem::LockMismatch);
    assert_eq!(reason(1, "exit 1"), JobProblem::ComposerFailed);
    assert_eq!(
        reason(
            1,
            "echo 'Root composer.json requires php ^9.0 but your php version (8.5.14) does not'; exit 2"
        ),
        JobProblem::PackagesNeedOtherPhp
    );
    assert_eq!(
        reason(
            1,
            "echo \"The 'https://a.example' URL could not be accessed (HTTP 403)\"; exit 100"
        ),
        JobProblem::PackageSignIn
    );
    assert_eq!(
        reason(
            1,
            "echo 'curl error 6 while downloading https://a.example: Could not resolve host'; exit 100"
        ),
        JobProblem::PackagesUnreachable
    );
    let (problem, missing) = fails(
        1,
        "echo \"- Root composer.json requires PHP extension ext-gmp * but it is missing from your system.\"
         echo \"- spatie/pdf-to-image 1.2 requires ext-imagick * -> it is missing from your system.\"; exit 2",
        quiet,
    );
    assert_eq!(
        (problem, missing),
        (JobProblem::MissingExtensions, vec!["gmp".into(), "imagick".into()])
    );
    assert_eq!(reason(2, "exit 3"), JobProblem::BuildCommandFailed);
    assert_eq!(
        reason(3, "echo 'vendor/autoload.php not found.'; exit 1"),
        JobProblem::ReleaseIncomplete
    );
    // Whatever the step said, the kernel's word counts.
    assert_eq!(fails(2, "exit 1", "oom 3\noom_kill 1\n").0, JobProblem::MemoryLimit);
    assert_eq!(fails(1, "exit 4", "oom 0\noom_kill 1\n").0, JobProblem::ServerMemory);
}

#[test]
fn a_disk_that_gets_short_ends_the_step_and_not_a_database() {
    let machine = Machine::new();
    machine.steps.borrow_mut()[0] = "sleep 0.5; exit 137";
    // Before the build there is room, and during it another program takes it.
    struct Taken<'a>(&'a Machine, Cell<u32>);
    impl Host for Taken<'_> {
        fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
            self.0.run(program, args, input, allowed)
        }
        fn short(&self, program: &str, args: &[&str], most: u64) -> Result<String> {
            self.0.short(program, args, most)
        }
        fn config(&self, path: &str) -> Result<Option<String>> {
            self.0.config(path)
        }
        fn records(&self) -> Result<Vec<Record>> {
            self.0.records()
        }
        fn work(&self, program: &str, args: &[&str], input: &[u8], hear: Hear) -> Result<Option<i32>> {
            self.0.work(program, args, input, hear)
        }
        fn room(&self, path: &str) -> Result<Room> {
            self.1.set(self.1.get() + 1);
            let room = self.0.room(path)?;
            // The first two looks are before the step.
            Ok(if self.1.get() > 2 {
                Room { free: 4 * GIB, ..room }
            } else {
                room
            })
        }
    }
    fs::create_dir(machine.dir.path().join("packages/7")).unwrap();
    let taken = Taken(&machine, Cell::new(0));
    let jobs = Jobs {
        host: &taken,
        lane: Lane::Builds,
        dir: machine.dir.path().join("jobs"),
        pipes: machine.dir.path().join("pipes"),
        lock: machine.dir.path().join("lock"),
    };
    let work = BuildWork {
        site: 7,
        owner: "owner-7".into(),
        code: "https://codeload.example.com/a".into(),
        sign_in: None,
        install: None,
        used_mib: None,
        frontend: None,
        fresh: false,
    };
    let request = JobRequest {
        id: ID.into(),
        work: JobWork::Build(work.clone()),
        limits: JobLimits::BUILD,
    };
    let mut status = super::super::restore::tests::status(ID);
    let problem = jobs.build(&request).run(&mut status, &work).unwrap();
    assert_eq!(problem, Some(JobProblem::DiskSpace));
    assert_eq!(status.space.unwrap().free, 4 * GIB);
    let calls = machine.calls.borrow();
    let ends = calls
        .iter()
        .filter(|call| call.contains("kill --signal=SIGKILL sokmo-build-step.service"));
    assert_eq!(ends.count(), 1);
    // 300 MB without the 100 MB of files that were only read, and 10 MB on the disk.
    assert_eq!(status.build.unwrap().peak_mib, 210);
}

#[test]
fn no_step_begins_once_the_reserve_is_gone() {
    // The step itself ends well, and takes the last room as it does.
    for (at, act) in [
        (1, "echo Installing; echo 4096 > ../../../free"),
        (
            3,
            "printf release > ../out/release.tar.gz; echo 4096 > ../../../free; echo PHP 8.5.14",
        ),
    ] {
        let machine = Machine::new();
        machine.steps.borrow_mut()[at] = act;
        let status = machine.build(|_| {});
        assert_eq!(status.problem, Some(JobProblem::DiskSpace), "{at}");
        let space = status.space.unwrap();
        assert_eq!((space.needed, space.free), (5 * GIB, 4 * GIB));
        assert_eq!(machine.units().len(), at + 1);
        assert!(machine.left("ready").is_empty());
    }

    // Composer comes between two steps.
    let machine = Machine::new();
    fs::write(machine.dir.path().join("free-after-composer"), "4096").unwrap();
    assert_eq!(machine.build(|_| {}).problem, Some(JobProblem::DiskSpace));
    assert_eq!(machine.units().len(), 1);
}

/// What a build ends with when nobody can end it for good.
fn run(machine: &Machine) -> Result<Option<JobProblem>> {
    let (request, work) = machine.request(|_| {});
    keep(machine, machine.dir.path(), &work).unwrap();
    let mut status = super::super::restore::tests::status(ID);
    machine.jobs().build(&request).run(&mut status, &work)
}

#[test]
fn a_disk_that_does_not_say_its_room_is_no_disk_with_room() {
    let machine = Machine::new();
    machine.steps.borrow_mut()[3] =
        "printf release > ../out/release.tar.gz; echo unknown > ../../../free; echo PHP 8.5.14";
    assert!(run(&machine).is_err());
}

#[test]
fn a_disk_that_is_full_to_the_last_file_is_still_the_reason() {
    use std::os::unix::fs::PermissionsExt;
    let machine = Machine::new();
    // Not even the status of the build can be saved.
    machine.steps.borrow_mut()[1] = "echo 0 > ../../../free; chmod 500 ../../../jobs";
    let problem = run(&machine);
    fs::set_permissions(machine.dir.path().join("jobs"), Permissions::from_mode(0o700)).unwrap();
    assert_eq!(problem.unwrap(), Some(JobProblem::DiskSpace));
}

#[test]
fn a_release_is_ready_only_when_the_deploy_has_room_for_its_copy() {
    // The deploy copies the packed release before it unpacks it. The code of the build is about what it unpacks.
    let built = |free: &str| {
        let machine = Machine::new();
        machine.steps.borrow_mut()[3] =
            "head -c 2097152 /dev/zero > ../out/release.tar.gz; mv ../../../after ../../../free; echo PHP 8.5.14";
        fs::write(machine.dir.path().join("after"), free).unwrap();
        let status = machine.build(|_| {});
        (status.problem, status.space, machine.left("ready").len())
    };
    let space = Space {
        needed: 5 * GIB + 2 * MIB,
        free: 5 * GIB + MIB,
    };
    assert_eq!(built("5121"), (Some(JobProblem::DiskSpace), Some(space), 0));
    assert_eq!(built("5122"), (None, None, 1));
}

#[test]
fn a_build_that_nobody_ended_is_cleaned_up_before_the_next_and_a_fresh_release_stays() {
    let machine = Machine::new();
    let root = machine.dir.path();
    fs::create_dir_all(root.join("work/old/app/vendor")).unwrap();
    // Root never follows what a build left.
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("marker"), "stays").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("work/old/app/link")).unwrap();
    fs::create_dir(root.join("ready").join(ID)).unwrap();
    clean(&machine, root).unwrap();
    assert!(machine.left("work").is_empty());
    assert_eq!(machine.left("ready"), [ID]);
    assert_eq!(fs::read_to_string(outside.join("marker")).unwrap(), "stays");
    assert!(machine.calls.borrow().contains(&format!("{SYSTEMCTL} stop {SLICE}")));
}

#[test]
fn the_oldest_packages_go_first_and_a_repository_goes_whole() {
    let machine = Machine::new();
    let kept = machine.dir.path().join("packages/7");
    let write = |name: &str, size: usize, age: u64| {
        let path = kept.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![0; size]).unwrap();
        let time = SystemTime::now() - Duration::from_secs(age);
        let times = fs::FileTimes::new().set_accessed(time).set_modified(time);
        File::open(&path).unwrap().set_times(times).unwrap();
    };
    write("files/acme/new.zip", 400, 10);
    write("files/acme/old.zip", 400, 1000);
    write("vcs/shop/one", 300, 100);
    write("vcs/shop/two", 300, 100);
    keep_newest(&kept, 1100).unwrap();
    assert!(kept.join("files/acme/new.zip").exists() && kept.join("vcs/shop/two").exists());
    assert!(!kept.join("files/acme/old.zip").exists());
    keep_newest(&kept, 600).unwrap();
    assert!(kept.join("files/acme/new.zip").exists() && !kept.join("vcs/shop").exists());
}

fn versions(now: &str, before: Option<&str>) -> ComposerVersions {
    ComposerVersions {
        now: now.into(),
        before: before.map(Into::into),
        chosen: false,
    }
}

fn chosen(now: &str, before: Option<&str>) -> ComposerVersions {
    ComposerVersions {
        chosen: true,
        ..versions(now, before)
    }
}

/// As if they were installed before. The last look was `ago` seconds ago.
fn installed(machine: &Machine, list: &ComposerVersions, ago: i64, worked: bool) {
    let composer = composer(machine, machine.dir.path());
    for version in [Some(&list.now), list.before.as_ref()].into_iter().flatten() {
        fs::write(composer.program(version), version).unwrap();
        fs::write(composer.sum(version), sha256(&composer.program(version)).unwrap()).unwrap();
    }
    let folder = machine.dir.path().join("composer");
    fs::write(folder.join("versions.json"), serde_json::to_vec(list).unwrap()).unwrap();
    let at = super::super::now().as_secs().checked_add_signed(-ago).unwrap();
    let look = source::Look { at, worked };
    fs::write(folder.join("look.json"), serde_json::to_vec(&look).unwrap()).unwrap();
}

/// What a build uses, what is here then, and what the log says about it.
fn ready(machine: &Machine) -> (String, ComposerVersions, Vec<String>) {
    let mut said = Vec::new();
    let composer = composer(machine, machine.dir.path());
    let (version, versions) = composer.ready(&mut |line| said.push(line.to_owned())).unwrap();
    assert_eq!(composer.versions().unwrap(), versions);
    (version, versions, said)
}

/// How often it asked getcomposer.org.
fn asked(machine: &Machine) -> usize {
    let calls = machine.calls.borrow();
    calls.iter().filter(|call| call.starts_with("/usr/bin/curl")).count()
}

#[test]
fn composer_is_the_published_file_and_the_one_from_before_stays() {
    let machine = Machine::new();
    let composer = composer(&machine, machine.dir.path());
    let set = |version| composer.set(version, None, &mut |_| Ok(()));
    assert_eq!(composer.versions(), None);
    machine.published.replace(Some("ab".repeat(32)));
    assert!(composer.ready(&mut |_| ()).is_err());
    assert!(machine.left("composer").is_empty());

    machine.published.replace(None);
    // Not the next major version, and not the one with the highest text.
    let first = ("2.11.4".to_owned(), versions("2.11.4", None), Vec::<String>::new());
    assert_eq!(ready(&machine), first);
    let before = asked(&machine);
    assert_eq!(ready(&machine), first);
    assert_eq!(asked(&machine), before);

    installed(&machine, &versions("2.10.1", Some("2.9.0")), 0, true);
    assert_eq!(set(None).unwrap(), versions("2.11.4", Some("2.10.1")));
    let two = |one: &str, other: &str| {
        let files = [one, other].map(|version| [format!("{version}.phar"), format!("{version}.sha256")]);
        [files.concat(), vec!["look.json".into(), "versions.json".into()]].concat()
    };
    assert_eq!(machine.left("composer"), two("2.10.1", "2.11.4"));
    // Asked twice, it goes back once, and stays there.
    let before = asked(&machine);
    for _ in 0..2 {
        assert_eq!(set(Some("2.10.1")).unwrap(), chosen("2.10.1", Some("2.11.4")));
    }
    assert_eq!(asked(&machine), before);
    // The same version, and from now on by itself again.
    machine.stable.replace(vec!["2.10.1"]);
    assert_eq!(set(None).unwrap(), versions("2.10.1", Some("2.11.4")));
}

#[test]
fn a_build_looks_for_a_newer_composer_once_a_day_and_after_a_failure_once_an_hour() {
    const NOW: u64 = 1_800_000_000;
    const HOUR: u64 = 60 * 60;
    let ago = |seconds: u64, worked| {
        Some(source::Look {
            at: NOW - seconds,
            worked,
        })
    };
    let later = |worked| Some(source::Look { at: NOW + 1, worked });
    for (last, by_itself, damaged, chosen_and_damaged) in [
        (None, true, true, true),
        (ago(0, true), false, true, true),
        (ago(24 * HOUR - 1, true), false, true, true),
        (ago(24 * HOUR, true), true, true, true),
        (ago(0, false), false, false, false),
        (ago(HOUR - 1, false), false, false, false),
        (ago(HOUR, false), true, true, true),
        // The clock was set back.
        (later(true), true, true, true),
        (later(false), true, true, true),
        (ago(NOW, true), true, true, true),
    ] {
        assert_eq!(source::looks(last, NOW, false, false), by_itself, "{last:?}");
        assert_eq!(source::looks(last, NOW, false, true), damaged, "{last:?}");
        assert_eq!(source::looks(last, NOW, true, true), chosen_and_damaged, "{last:?}");
        assert!(!source::looks(last, NOW, true, false), "{last:?}");
    }
}

const DAY: i64 = 24 * 60 * 60;

#[test]
fn a_build_brings_composer_up_to_date_and_says_so() {
    let machine = Machine::new();
    installed(&machine, &versions("2.10.1", Some("2.9.0")), DAY, true);
    let status = machine.build(|_| {});
    let log = machine.log();
    let said = "Composer was brought up to date, from 2.10.1 to 2.11.4.";
    let at = log.iter().position(|line| line == said).unwrap();
    assert_eq!(log[at + 1], "Composer 2.11.4, PHP 8.5");
    assert_eq!(status.build.unwrap().composer.as_deref(), Some("2.11.4"));
    assert_eq!(status.composer, Some(versions("2.11.4", Some("2.10.1"))));
    // A build that waits for nothing else must not wait long for this.
    let calls = machine.calls.borrow();
    let seconds: Vec<_> = calls
        .iter()
        .filter_map(|call| {
            call.strip_prefix("/usr/bin/curl")?
                .split_once("--max-time ")?
                .1
                .split(' ')
                .next()
        })
        .collect();
    assert_eq!(seconds, ["5", "5", "20"]);
    assert!(calls.iter().all(|call| !call.contains("--retry 3")));
    drop(calls);

    // The next one of the same day does not look.
    let before = asked(&machine);
    assert_eq!(ready(&machine).0, "2.11.4");
    assert_eq!(asked(&machine), before);
}

#[test]
fn a_look_that_fails_stops_no_build_and_waits_an_hour() {
    // A person reads it, so no command with its options.
    let silent_source = "Could not look for a newer Composer: getcomposer.org gave no answer that can be used.";
    for silent in [&["/versions"][..], &[".sha256sum"], &["/composer.phar"]] {
        let machine = Machine::new();
        let old = versions("2.10.1", Some("2.9.0"));
        installed(&machine, &old, DAY, true);
        machine.silent.set(silent);
        let (version, here, said) = ready(&machine);
        assert_eq!((version.as_str(), here), ("2.10.1", old.clone()));
        assert_eq!(said, [silent_source]);
        assert!(!machine.left("composer").contains(&"new.phar".to_owned()));
        // It answers again, and the next build of this hour does not ask.
        machine.silent.set(&[]);
        let before = asked(&machine);
        assert_eq!(ready(&machine), ("2.10.1".to_owned(), old.clone(), Vec::new()));
        assert_eq!(asked(&machine), before);
        installed(&machine, &old, 60 * 60, false);
        assert_eq!(ready(&machine).0, "2.11.4");
    }
    // An answer without an end must not take the memory of the build.
    for endless in ["/versions", ".sha256sum"] {
        let machine = Machine::new();
        installed(&machine, &versions("2.10.1", None), DAY, true);
        machine.endless.set(Some(endless));
        let (version, _, said) = ready(&machine);
        assert_eq!(version, "2.10.1");
        assert_eq!(said, [silent_source]);
    }
    // Another file than the published one, and a disk that takes nothing.
    let machine = Machine::new();
    for (published, save) in [
        (Some("ab".repeat(32)), Save::Works),
        (None, Save::NoRoom),
        (None, Save::Fails),
    ] {
        installed(&machine, &versions("2.10.1", None), DAY, true);
        machine.published.replace(published);
        machine.save.set(save);
        assert_eq!(ready(&machine).0, "2.10.1");
    }
    // The list was in its place already.
    machine.save.set(Save::FailsAfter);
    installed(&machine, &versions("2.10.1", None), DAY, true);
    assert_eq!(ready(&machine).0, "2.11.4");
}

#[test]
fn a_look_that_is_cut_off_counts_as_one_that_failed() {
    let machine = Machine::new();
    installed(&machine, &versions("2.10.1", None), DAY, true);
    ready(&machine);
    let worked = |look: &[u8]| serde_json::from_slice::<source::Look>(look).unwrap().worked;
    assert!(!worked(&machine.look.borrow()));
    assert!(worked(
        &fs::read(machine.dir.path().join("composer/look.json")).unwrap()
    ));
}

#[test]
fn the_newest_is_never_an_older_one_or_the_next_major_version() {
    let machine = Machine::new();
    for (stable, now) in [
        (vec!["3.0.0", "2.11.3"], "2.11.4"),
        (vec!["3.0.0"], "2.11.4"),
        (vec!["3.0.0", "2.12.0"], "2.12.0"),
    ] {
        installed(&machine, &versions("2.11.4", None), DAY, true);
        machine.stable.replace(stable);
        assert_eq!(ready(&machine).0, now);
    }
}

#[test]
fn a_chosen_composer_stays_until_somebody_wants_the_newest_again() {
    let machine = Machine::new();
    let kept = chosen("2.10.1", Some("2.11.3"));
    installed(&machine, &kept, 400 * DAY, true);
    assert_eq!(ready(&machine), ("2.10.1".to_owned(), kept, Vec::new()));
    assert_eq!(asked(&machine), 0);
    let composer = composer(&machine, machine.dir.path());
    let new = versions("2.11.4", Some("2.10.1"));
    assert_eq!(composer.set(None, None, &mut |_| Ok(())).unwrap(), new);
    // That was the look of this day.
    let before = asked(&machine);
    assert_eq!(ready(&machine), ("2.11.4".to_owned(), new, Vec::new()));
    assert_eq!(asked(&machine), before);
}

#[test]
fn the_newest_composer_is_the_one_that_the_person_saw() {
    let machine = Machine::new();
    let composer = composer(&machine, machine.dir.path());
    let take = |offered| composer.set(None, Some(offered), &mut |_| Ok(())).unwrap();
    // 2.11.4 came out after the page was read.
    installed(&machine, &chosen("2.9.0", None), DAY, true);
    let shown = versions("2.10.1", Some("2.9.0"));
    assert_eq!(take("2.10.1"), shown);
    // That was no look, so the next build does not have to wait a day for it.
    assert_eq!(ready(&machine).1, versions("2.11.4", Some("2.10.1")));

    // A build brought a newer one before the server read the job.
    let before = asked(&machine);
    assert_eq!(take("2.10.1"), versions("2.11.4", Some("2.10.1")));
    // Nothing newer: from now on by itself again, also without the internet.
    installed(&machine, &chosen("2.11.4", None), DAY, true);
    assert_eq!(take("2.11.4"), versions("2.11.4", None));
    assert_eq!(asked(&machine), before);
}

#[test]
fn an_update_never_brings_an_older_composer() {
    let machine = Machine::new();
    let composer = composer(&machine, machine.dir.path());
    machine.stable.replace(vec!["2.11.3"]);
    for (offered, list) in [(Some("2.11.3"), "{"), (None, "{"), (None, "")] {
        installed(&machine, &versions("2.11.4", None), 0, true);
        if !list.is_empty() {
            fs::write(machine.dir.path().join("composer/versions.json"), list).unwrap();
        }
        let new = composer.set(None, offered, &mut |_| Ok(())).unwrap();
        assert_eq!(new, versions("2.11.4", None), "{offered:?} {list}");
    }
}

#[test]
fn damage_never_leaves_a_server_without_composer() {
    let machine = Machine::new();
    let composer = composer(&machine, machine.dir.path());
    let list = machine.dir.path().join("composer/versions.json");
    let (both, choice) = (versions("2.11.4", Some("2.10.1")), chosen("2.10.1", Some("2.11.4")));

    // A power cut can leave a file with its name and without its content. It comes again, the same day too.
    for list in [&both, &choice] {
        installed(&machine, list, 0, true);
        fs::write(composer.program(&list.now), "").unwrap();
        let (version, here, said) = ready(&machine);
        assert_eq!((&version, &here), (&list.now, list));
        assert!(said[0].contains("is new again"), "{said:?}");
    }
    // Without the internet, the other one builds. The choice stays, for when it can be had again.
    machine.silent.set(&["/versions", ".sha256sum", "/composer.phar"]);
    for (list, other) in [(&both, "2.10.1"), (&choice, "2.11.4")] {
        installed(&machine, list, 0, true);
        fs::remove_file(composer.program(&list.now)).unwrap();
        let (version, here, said) = ready(&machine);
        assert_eq!((version.as_str(), &here), (other, list));
        assert!(said[0].starts_with("Could not repair Composer"), "{said:?}");
        assert!(said[1].ends_with(&format!("This build uses {other}.")), "{said:?}");
        let before = asked(&machine);
        assert_eq!(ready(&machine).0, other);
        assert_eq!(asked(&machine), before);
    }
    // Without the list, the files say what is here.
    for damage in ["", "{\"now\":\"../../etc\"}"] {
        installed(&machine, &both, 0, true);
        fs::write(&list, damage).unwrap();
        let (version, here, said) = ready(&machine);
        assert_eq!((version.as_str(), &here, said.len()), ("2.11.4", &both, 1));
        assert_eq!(ready(&machine).2, Vec::<String>::new());
    }
    // Nothing is left at all.
    installed(&machine, &choice, 0, true);
    for version in ["2.10.1", "2.11.4"] {
        fs::write(composer.program(version), "").unwrap();
    }
    assert!(composer.ready(&mut |_| ()).is_err());
    machine.silent.set(&[]);
    assert_eq!(ready(&machine).1, chosen("2.10.1", None));
}

#[test]
fn a_complete_composer_that_no_list_names_builds_when_nothing_else_can() {
    let machine = Machine::new();
    let composer = composer(&machine, machine.dir.path());
    let folder = machine.dir.path().join("composer");
    machine.silent.set(&["/versions", ".sha256sum", "/composer.phar"]);
    for list in [versions("2.11.3", None), chosen("2.11.3", Some("2.11.2"))] {
        // The power went after the new one was complete, and before the list had its name.
        installed(&machine, &versions("2.11.4", None), 0, true);
        fs::write(folder.join("versions.json"), serde_json::to_vec(&list).unwrap()).unwrap();
        for version in [Some(&list.now), list.before.as_ref()].into_iter().flatten() {
            fs::write(composer.program(version), "").unwrap();
        }
        let (version, here, said) = ready(&machine);
        assert_eq!(version, "2.11.4");
        assert_eq!((here.now.as_str(), here.chosen), ("2.11.3", list.chosen));
        assert!(said[1].ends_with("This build uses 2.11.4."), "{said:?}");
        let kept = fs::read(folder.join("versions.json")).unwrap();
        assert_eq!(serde_json::from_slice::<ComposerVersions>(&kept).unwrap(), list);
    }
}

#[test]
fn a_repair_brings_no_older_composer() {
    let machine = Machine::new();
    let composer = composer(&machine, machine.dir.path());
    let damage = || {
        installed(&machine, &versions("2.11.4", None), 0, true);
        fs::write(composer.program("2.11.4"), "").unwrap();
    };
    // 2.11.4 was taken back, and its file can still be had.
    machine.stable.replace(vec!["2.11.3"]);
    damage();
    assert_eq!(ready(&machine).1, versions("2.11.4", None));
    // It is gone. The build ends, and a person can still want what is offered.
    damage();
    machine.silent.set(&["/2.11.4/composer.phar"]);
    assert!(composer.ready(&mut |_| ()).is_err());
    assert_eq!(composer.versions(), None);
    assert_eq!(
        composer.set(None, None, &mut |_| Ok(())).unwrap(),
        versions("2.11.3", None)
    );
    // A newer one takes its place.
    damage();
    machine.stable.replace(vec!["2.11.5"]);
    assert_eq!(ready(&machine).0, "2.11.5");
    // When that one or the list cannot be had, the same one comes again.
    let newest: &[&str] = &["/2.11.5/composer.phar"];
    for silent in [newest, &["/versions"]] {
        machine.silent.set(silent);
        damage();
        for other in ["2.11.3", "2.11.5"] {
            fs::remove_file(composer.program(other)).ok();
        }
        assert_eq!(ready(&machine).1, versions("2.11.4", None), "{silent:?}");
    }
}

#[test]
fn a_build_that_is_cut_off_after_an_update_still_tells_it() {
    let machine = Machine::new();
    installed(&machine, &versions("2.10.1", None), DAY, true);
    machine.steps.borrow_mut()[1] = "cp ../../../jobs/*.json ../../../then.json";
    machine.build(|_| {});
    // As if the power went during the packages.
    let job = machine.dir.path().join(format!("jobs/{ID}.json"));
    fs::rename(machine.dir.path().join("then.json"), job).unwrap();
    machine.jobs().finish(ID, "signal").unwrap();
    let status = machine.jobs().read(ID).unwrap().unwrap();
    assert_eq!(status.state, JobState::Failed);
    assert_eq!(status.composer, Some(versions("2.11.4", Some("2.10.1"))));
}

#[test]
fn a_composer_has_its_checksum_before_it_has_its_name() {
    let machine = Machine::new();
    installed(&machine, &versions("2.10.1", None), DAY, true);
    // It cannot get its name here, so everything stops at that moment.
    let name = machine.dir.path().join("composer/2.11.4.phar");
    fs::create_dir_all(name.join("in the way")).unwrap();
    assert_eq!(ready(&machine).0, "2.10.1");
    let sum = fs::read_to_string(machine.dir.path().join("composer/2.11.4.sha256")).unwrap();
    let phar = "58e86e9db4df2f3af22d0ffff24cd699dd8e52f161b83a9ef3a7a8db7fcab617";
    assert_eq!(sum, phar);
}

#[test]
fn a_download_that_was_cut_off_is_done_again() {
    let machine = Machine::new();
    installed(&machine, &versions("2.10.1", None), DAY, true);
    let composer = composer(&machine, machine.dir.path());
    // As if the power went between the two.
    fs::write(composer.sum("2.11.4"), "ab".repeat(32)).unwrap();
    fs::write(machine.dir.path().join("composer/new.phar"), "half").unwrap();
    assert_eq!(composer.versions(), Some(versions("2.10.1", None)));
    assert_eq!(ready(&machine).1, versions("2.11.4", Some("2.10.1")));
    assert!(!machine.left("composer").contains(&"new.phar".to_owned()));
}

#[test]
fn a_change_of_composer_that_is_cut_off_says_what_really_happened() {
    let machine = Machine::new();
    let jobs = machine.jobs();
    let list = |list| installed(&machine, &list, 0, true);
    let old = || versions("2.11.4", Some("2.10.1"));
    let new = || chosen("2.10.1", Some("2.11.4"));
    let cut = |told: Option<ComposerVersions>| {
        let mut status = super::super::restore::tests::status(ID);
        status.kind = sokmo_engine::job::JobKind::SetComposer;
        status.composer = told;
        jobs.write(&mut status).unwrap();
        jobs.finish(ID, "signal").unwrap();
        let status = jobs.read(ID).unwrap().unwrap();
        (status.state, status.composer)
    };
    list(old());
    assert_eq!(cut(None), (JobState::Failed, Some(old())));
    assert_eq!(cut(Some(new())), (JobState::Failed, Some(old())));
    list(new());
    assert_eq!(cut(Some(new())), (JobState::Succeeded, Some(new())));
}

#[test]
fn a_change_of_composer_writes_what_it_is_about_to_do() {
    let machine = Machine::new();
    let jobs = machine.jobs();
    let old = || versions("2.11.4", Some("2.10.1"));
    let new = || chosen("2.10.1", Some("2.11.4"));
    let request = JobRequest {
        id: ID.into(),
        work: JobWork::SetComposer {
            version: None,
            newest: None,
        },
        limits: JobLimits::COMPOSER,
    };
    let change = |save: Save, version: &str| {
        installed(&machine, &old(), 0, true);
        machine.save.set(save);
        let mut status = super::super::restore::tests::status(ID);
        status.kind = sokmo_engine::job::JobKind::SetComposer;
        jobs.write(&mut status).unwrap();
        let problem = jobs
            .build(&request)
            .set_composer(&mut status, Some(version), None)
            .unwrap();
        (problem, status.composer)
    };
    assert_eq!(change(Save::Works, "2.10.1"), (None, Some(new())));

    // Cut off right after the change: the file that the job itself wrote before says that it worked.
    fs::write(
        machine.dir.path().join(format!("jobs/{ID}.json")),
        &*machine.told.borrow(),
    )
    .unwrap();
    let status = jobs.read(ID).unwrap().unwrap();
    assert_eq!((status.state, status.composer), (JobState::Running, Some(new())));
    jobs.finish(ID, "signal").unwrap();
    let status = jobs.read(ID).unwrap().unwrap();
    assert_eq!((status.state, status.composer), (JobState::Succeeded, Some(new())));

    // An error while it is saved is not one of the download, and can come after the change.
    assert_eq!(change(Save::FailsAfter, "2.10.1"), (None, Some(new())));
    assert_eq!(
        change(Save::Fails, "2.10.1"),
        (Some(JobProblem::ComposerNotSaved), Some(old()))
    );
    assert_eq!(
        change(Save::NoRoom, "2.9.10"),
        (Some(JobProblem::ComposerNotSaved), Some(old()))
    );
    machine.published.replace(Some("ab".repeat(32)));
    assert_eq!(
        change(Save::Works, "2.9.10"),
        (Some(JobProblem::ComposerSource), Some(old()))
    );
}

#[test]
fn only_names_get_through_to_this_server() {
    let resolvers = ["127.0.0.53", "2001:db8::53"].map(|text| text.parse().unwrap()).into();
    let rules = sandbox::rules(990, &resolvers);
    let position = |text: &str| rules.find(text).unwrap_or_else(|| panic!("{text}: {rules}"));
    for allowed in [
        "ip daddr 127.0.0.53 udp dport 53 accept",
        "ip daddr 127.0.0.53 tcp dport 53 accept",
        "ip6 daddr 2001:db8::53 udp dport 53 accept",
    ] {
        assert!(position(allowed) < position("oifname \"lo\" reject"));
    }
    assert_eq!(rules.matches("accept").count(), 5);
    // A packet without a user, such as the kernel's own answers, must never meet these.
    assert!(rules.contains("meta skuid 990 jump builds") && !rules.contains("!="));
    assert!(rules.contains("169.254.0.0/16") && rules.contains("100.64.0.0/10") && rules.contains("fc00::/7"));
}

#[test]
fn a_long_log_keeps_its_start_and_its_end_and_is_read_in_parts() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("log");
    assert_eq!(log::read(&path, 5).unwrap().next, 5);
    let mut log = Log::new(&path, vec!["planted-token".into()]).unwrap();
    log.step(JobStep::InstallingPackages);
    for number in 0..5000 {
        log.say(&format!("line {number} {}", "x".repeat(60)));
    }
    // A cut never leaves the start of a secret.
    log.say(&format!("{}planted-token", "y".repeat(995)));
    log.step(JobStep::PreparingApp);
    log.say("");
    log.say("done");
    let (mut from, mut lines) = (0, Vec::new());
    loop {
        let part = log::read(&path, from).unwrap();
        from = part.next;
        lines.extend(part.lines);
        if !part.more {
            break;
        }
    }
    assert!(lines[0].text.starts_with("line 0 ") && lines[0].step == JobStep::InstallingPackages);
    let texts: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
    assert!(texts.iter().any(|text| text.ends_with("lines are left out here)")));
    assert!(texts.iter().any(|text| text.starts_with("line 4999 ")));
    assert!(!texts.iter().any(|text| text.contains("plan")), "{texts:?}");
    assert_eq!(
        (texts[texts.len() - 1], lines.last().unwrap().step),
        ("done", JobStep::PreparingApp)
    );
    assert!(fs::metadata(&path).unwrap().len() < 130 * 1024);

    // Half a line waits for its end.
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    io::Write::write_all(&mut file, b"preparing_app\thalf").unwrap();
    assert!(log::read(&path, from).unwrap().lines.is_empty());
}

#[test]
fn a_site_that_is_not_here_is_never_built() {
    let machine = Machine::new();
    let work = |site, owner: &str| BuildWork {
        site,
        owner: owner.into(),
        code: "https://codeload.example.com/a".into(),
        sign_in: None,
        install: None,
        used_mib: None,
        frontend: None,
        fresh: false,
    };
    assert!(known(&machine, &work(7, "owner-7")).is_ok());
    assert!(known(&machine, &work(7, "owner-8")).is_err() && known(&machine, &work(8, "owner-7")).is_err());
}

#[test]
fn a_build_that_is_cut_off_says_why_and_leaves_nothing() {
    for (events, result, problem) in [
        ("oom 0\noom_kill 0\n", "timeout", JobProblem::TimeLimit),
        ("oom 2\noom_kill 1\n", "signal", JobProblem::MemoryLimit),
        ("oom 0\noom_kill 1\n", "signal", JobProblem::ServerMemory),
        ("oom 0\noom_kill 0\n", "signal", JobProblem::Interrupted),
    ] {
        let machine = Machine::new();
        machine.events.set(events);
        fs::create_dir_all(machine.dir.path().join("work").join(ID).join("app")).unwrap();
        fs::create_dir(machine.dir.path().join("ready").join(ID)).unwrap();
        let jobs = machine.jobs();
        let mut status = super::super::restore::tests::status(ID);
        status.kind = sokmo_engine::job::JobKind::Build;
        jobs.write(&mut status).unwrap();
        jobs.finish(ID, result).unwrap();
        let status = jobs.read(ID).unwrap().unwrap();
        assert_eq!((status.state, status.problem), (JobState::Failed, Some(problem)));
        assert!(machine.left("work").is_empty() && machine.left("ready").is_empty());
    }
}

#[test]
fn damaged_neighbour_keeps_the_build_account_reserved_and_other_builds_running() -> Result<()> {
    let machine = Machine::new();
    machine.sites.replace(vec![1, 2, 3]);
    machine.damage.set(Some("workers"));
    sandbox::make_user(&machine)?;
    for site in [1, 3] {
        let (request, work) = machine.request(|work| {
            work.site = site;
            work.owner = format!("owner-{site}");
        });
        assert!(machine.jobs().build(&request).php(&work)?.is_some());
    }
    machine.damage.set(Some("database"));
    let error = sandbox::make_user(&machine).unwrap_err().to_string();
    assert!(
        error.contains("site 2") && error.contains("2.json") && !error.contains("test-content"),
        "{error}"
    );
    Ok(())
}
