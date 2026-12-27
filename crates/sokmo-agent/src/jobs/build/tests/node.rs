//! Node.js from nodejs.org, which here is a folder with small packed programs.

use sokmo_engine::build::{Frontend, PackageManager};

use super::*;

/// What nodejs.org does.
pub struct Site {
    versions: RefCell<Vec<&'static str>>,
    /// No answer at all.
    pub silent: Cell<bool>,
    /// It gives another file than the one in its list.
    damaged: Cell<bool>,
    /// The download ends in the middle.
    cut: Cell<bool>,
    /// curl has no room to write.
    full: Cell<bool>,
    /// How long each answer takes.
    pub slow: Cell<Duration>,
    /// The number of the answer for the list.
    code: Cell<&'static str>,
    pub xz: Cell<bool>,
    asked: RefCell<Vec<String>>,
}

impl Default for Site {
    fn default() -> Self {
        Self {
            versions: RefCell::new(vec!["22.24.0", "24.11.1", "24.24.0", "26.15.1"]),
            silent: Cell::default(),
            damaged: Cell::default(),
            cut: Cell::default(),
            full: Cell::default(),
            slow: Cell::default(),
            code: Cell::new("200"),
            xz: Cell::new(true),
            asked: RefCell::default(),
        }
    }
}

/// The program behind `bin/npm`, which is a link.
const NPM: &str = "lib/node_modules/npm/bin/npm-cli.js";

/// The packed program as it is published, with the parts that nobody needs here.
fn packed(name: &str, version: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join(name);
    for folder in [
        "bin",
        "include/node",
        "share/doc",
        "lib/node_modules/npm/share",
        "lib/node_modules/npm/bin",
    ] {
        fs::create_dir_all(inside.join(folder)).unwrap();
    }
    for (file, text) in [
        ("bin/node", format!("program {version}")),
        ("include/node/node.h", "header".into()),
        ("share/doc/node.md", "text".into()),
        ("lib/node_modules/npm/share/npm.js", "npm".into()),
        (NPM, "npm of this version".into()),
    ] {
        fs::write(inside.join(file), text).unwrap();
    }
    std::os::unix::fs::symlink(format!("../{NPM}"), inside.join("bin/npm")).unwrap();
    let made = std::process::Command::new("tar")
        .args(["-czf", "-", "-C"])
        .arg(dir.path())
        .arg(name)
        .output()
        .unwrap();
    assert!(made.status.success());
    made.stdout
}

pub fn really(program: &str, args: &[&str]) -> Result<String> {
    let done = std::process::Command::new(program).args(args).output()?;
    ensure!(
        done.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    Ok(String::new())
}

impl Site {
    pub fn answered(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }

    pub fn answer(&self, args: &[&str], allowed: &[i32]) -> Result<String> {
        let address = args.last().unwrap();
        self.asked.borrow_mut().push((*address).to_owned());
        std::thread::sleep(self.slow.get());
        ensure!(!self.silent.get(), "/usr/bin/curl failed (exit status: 28)");
        let rest = address.strip_prefix("https://nodejs.org/dist/").unwrap();
        let (folder, file) = rest.split_once('/').unwrap();
        let cpu = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let names = |version: &str| ["tar.gz", "tar.xz"].map(|end| format!("node-v{version}-linux-{cpu}.{end}"));
        let sum = |bytes: &[u8]| -> String { Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect() };
        if file == "SHASUMS256.txt" {
            // Without this, curl would end with an error of its own for a version that does not exist.
            assert!(!args.contains(&"--fail"), "{args:?}");
            assert!(args.windows(2).any(|pair| pair == ["--write-out", "\n%{http_code}"]));
            let versions = self.versions.borrow();
            let version = match folder.strip_prefix("latest-v") {
                Some(major) => versions
                    .iter()
                    .rfind(|version| version.starts_with(&major[..major.len() - 1])),
                None => versions.iter().find(|version| **version == &folder[1..]),
            };
            let Some(version) = version else {
                return Ok("<html>404 Not Found</html>\n404".into());
            };
            let mut list = format!("{}  node-v{version}-linux-other.tar.xz\n", "0".repeat(64));
            for name in names(version) {
                let bytes = packed(name.split(".tar").next().unwrap(), version);
                PUBLISHED.with_borrow_mut(|files| files.insert(name.clone(), bytes.clone()));
                list.push_str(&format!("{}  {name}\n", sum(&bytes)));
            }
            return Ok(format!("{list}\n{}", self.code.get()));
        }
        assert!(args.contains(&"--fail"), "{args:?}");
        let mut bytes = PUBLISHED.with_borrow(|files| files[file].clone());
        if self.damaged.get() {
            bytes.push(0);
        }
        if self.cut.get() || self.full.get() {
            bytes.truncate(bytes.len() / 2);
        }
        let at = args.iter().position(|arg| *arg == "--output").unwrap();
        fs::write(args[at + 1], bytes)?;
        ensure!(!self.cut.get(), "/usr/bin/curl failed (exit status: 18)");
        ensure!(
            !self.full.get() || allowed.contains(&23),
            "/usr/bin/curl failed (exit status: 23)"
        );
        Ok(if self.full.get() { "23" } else { "0" }.into())
    }
}

thread_local! {
    /// The files behind the last list, because no two packed files are the same.
    static PUBLISHED: RefCell<BTreeMap<String, Vec<u8>>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn frontend(node: &str) -> Frontend {
    Frontend {
        node: node.into(),
        node_from: None,
        manager: PackageManager::Npm,
        manager_version: None,
        install: None,
        build: None,
        values: BTreeMap::new(),
    }
}

/// Each step of a good build with a frontend.
pub const WITH: [Act; 6] = [
    GOOD[0],
    GOOD[1],
    GOOD[2],
    "echo added 238 packages; echo tarball > ../../../frontend/7/npm/kept",
    "echo built in 2s",
    GOOD[3],
];

impl Machine {
    pub fn with_node(&self, node: &str) -> JobStatus {
        self.steps.replace(WITH.into());
        self.build(|work| work.frontend = Some(frontend(node)))
    }

    /// The code asks for a range that begins with `least`.
    fn with_node_from(&self, node: &str, least: &str) -> JobStatus {
        self.steps.replace(WITH.into());
        self.build(|work| {
            work.frontend = Some(Frontend {
                node_from: Some(least.into()),
                ..frontend(node)
            });
        })
    }

    fn asked(&self) -> Vec<String> {
        let asked = self.nodejs.asked.take();
        let short = |address: String| address.strip_prefix("https://nodejs.org/dist/").unwrap().to_owned();
        asked.into_iter().map(short).collect()
    }

    fn node(&self, path: &str) -> PathBuf {
        self.dir.path().join("node").join(path)
    }

    /// The last look for this major version was `ago` seconds before now.
    fn looked(&self, major: &str, ago: u64, worked: bool) {
        let at = super::super::super::now().as_secs() - ago;
        let look = serde_json::to_vec(&source::Look { at, worked }).unwrap();
        fs::write(self.node(&format!("look-{major}.json")), look).unwrap();
    }
}

fn used(status: &JobStatus) -> Option<&str> {
    assert_eq!(status.problem, None);
    status.build.as_ref().unwrap().node.as_deref()
}

const DAY: u64 = 24 * 60 * 60;

#[test]
fn a_major_version_becomes_its_newest_one_and_is_got_once() {
    let machine = Machine::new();
    let status = machine.with_node("24");
    assert_eq!(used(&status), Some("24.24.0"), "{:?}", machine.log());
    let cpu = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    assert_eq!(
        machine.asked(),
        [
            "latest-v24.x/SHASUMS256.txt".to_owned(),
            format!("v24.24.0/node-v24.24.0-linux-{cpu}.tar.xz")
        ]
    );
    // The program and npm, without the parts for people and for programs in C.
    assert!(machine.node("24.24.0/bin/node").is_file());
    assert!(machine.node("24.24.0/lib/node_modules/npm/share/npm.js").is_file());
    assert!(!machine.node("24.24.0/include").exists() && !machine.node("24.24.0/share").exists());
    let mut left = machine.left("node");
    left.sort();
    assert_eq!(left, ["24.24.0", "24.24.0.json", "look-24.json"]);

    assert_eq!(used(&machine.with_node("24")), Some("24.24.0"));
    assert!(machine.asked().is_empty());
}

#[test]
fn an_exact_version_stays_and_asks_nobody_again() {
    let machine = Machine::new();
    assert_eq!(used(&machine.with_node("24.11.1")), Some("24.11.1"));
    assert_eq!(machine.asked().len(), 2);
    machine.nodejs.silent.set(true);
    assert_eq!(used(&machine.with_node("24.11.1")), Some("24.11.1"));
    assert!(machine.asked().is_empty());
}

#[test]
fn a_server_without_xz_takes_the_other_file() {
    let machine = Machine::new();
    machine.nodejs.xz.set(false);
    assert_eq!(used(&machine.with_node("26")), Some("26.15.1"));
    assert!(machine.asked()[1].ends_with(".tar.gz"));
}

#[test]
fn a_build_looks_for_a_newer_one_once_a_day_and_says_what_changed() {
    let machine = Machine::new();
    machine.nodejs.versions.replace(vec!["24.11.1"]);
    machine.with_node("24");
    machine.nodejs.versions.replace(vec!["24.11.1", "24.24.0"]);
    machine.looked("24", DAY - 60, true);
    machine.asked();
    assert_eq!(used(&machine.with_node("24")), Some("24.11.1"));
    assert!(machine.asked().is_empty());

    machine.looked("24", DAY, true);
    assert_eq!(used(&machine.with_node("24")), Some("24.24.0"));
    let line = "Node.js was brought up to date, from 24.11.1 to 24.24.0.";
    assert!(machine.log().iter().any(|said| said == line), "{:?}", machine.log());
    // Another site can have chosen the old one.
    assert!(machine.node("24.11.1").is_dir());

    // The newest version was taken back.
    machine.nodejs.versions.replace(vec!["24.11.1"]);
    machine.looked("24", DAY, true);
    assert_eq!(used(&machine.with_node("24")), Some("24.24.0"));
}

/// The app asks for `^24.12`, and the server still has 24.11.1 from another build.
#[test]
fn a_version_that_is_too_old_for_the_app_is_not_used() {
    let machine = Machine::new();
    machine.nodejs.versions.replace(vec!["24.11.1"]);
    machine.with_node("24");
    machine.asked();

    // Neither when nodejs.org has no newer one, nor when it is silent.
    let status = machine.with_node_from("24", "24.12.0");
    assert_eq!(status.problem, Some(JobProblem::NodeVersion), "{:?}", machine.log());
    machine.nodejs.silent.set(true);
    let status = machine.with_node_from("24", "24.12.0");
    assert_eq!(status.problem, Some(JobProblem::NodeSource));
    machine.nodejs.silent.set(false);

    // The last look was a moment ago, and this build needs one all the same.
    machine.nodejs.versions.replace(vec!["24.11.1", "24.24.0"]);
    machine.looked("24", 60, true);
    assert_eq!(used(&machine.with_node_from("24", "24.12.0")), Some("24.24.0"));
    machine.asked();
    assert_eq!(used(&machine.with_node_from("24", "24.24.0")), Some("24.24.0"));
    assert!(machine.asked().is_empty());
}

#[test]
fn a_silent_nodejs_org_stops_only_a_build_that_has_no_version_here() {
    let machine = Machine::new();
    machine.nodejs.silent.set(true);
    let status = machine.with_node("24");
    assert_eq!(status.problem, Some(JobProblem::NodeSource));
    assert!(
        machine
            .log()
            .iter()
            .any(|line| line == "nodejs.org gave no answer that can be used")
    );
    assert_eq!(status.build.unwrap().node, None);

    machine.nodejs.silent.set(false);
    machine.with_node("24");
    machine.nodejs.silent.set(true);
    machine.looked("24", DAY, true);
    machine.asked();
    assert_eq!(used(&machine.with_node("24")), Some("24.24.0"));
    let line =
        "Could not look for a newer Node.js: nodejs.org gave no answer that can be used. This build uses 24.24.0.";
    assert!(machine.log().iter().any(|said| said == line), "{:?}", machine.log());
    assert_eq!(machine.asked().len(), 1);
    // Many builds in an hour lose that time once.
    assert_eq!(used(&machine.with_node("24")), Some("24.24.0"));
    assert!(machine.asked().is_empty());
}

#[test]
fn a_version_that_does_not_exist_is_said_and_no_reason_of_the_network() {
    for wanted in ["99", "24.99.0"] {
        let machine = Machine::new();
        assert_eq!(machine.with_node(wanted).problem, Some(JobProblem::NodeVersion));
        assert_eq!(machine.asked().len(), 1);
    }
    // nodejs.org is broken, which says nothing about the version.
    let machine = Machine::new();
    machine.nodejs.code.set("503");
    assert_eq!(machine.with_node("24").problem, Some(JobProblem::NodeSource));
}

#[test]
fn another_file_than_the_published_one_is_never_unpacked() {
    let machine = Machine::new();
    machine.nodejs.damaged.set(true);
    let status = machine.with_node("24");
    assert_eq!(status.problem, Some(JobProblem::NodeSource));
    let log = machine.log();
    assert!(
        log.iter().any(|line| line == "Node.js is not the published file"),
        "{log:?}"
    );
    assert!(!machine.calls.borrow().iter().any(|call| call.contains("/usr/bin/tar")));
    assert!(machine.left("node").is_empty(), "{:?}", machine.left("node"));
}

#[test]
fn a_download_that_is_cut_off_leaves_nothing_that_counts() {
    let machine = Machine::new();
    machine.nodejs.cut.set(true);
    assert_eq!(machine.with_node("24").problem, Some(JobProblem::NodeSource));
    assert!(machine.left("node").is_empty());

    // The power went while it was unpacked, and just before the last file.
    fs::create_dir_all(machine.node("new/bin")).unwrap();
    fs::write(machine.node("new/bin/node"), "half").unwrap();
    fs::write(machine.node("new.tar"), "half").unwrap();
    fs::create_dir_all(machine.node("24.24.0/bin")).unwrap();
    fs::write(machine.node("24.24.0/bin/node"), "half").unwrap();
    machine.nodejs.cut.set(false);
    machine.nodejs.silent.set(true);
    assert_eq!(machine.with_node("24").problem, Some(JobProblem::NodeSource));
    machine.nodejs.silent.set(false);
    assert_eq!(used(&machine.with_node("24")), Some("24.24.0"));
    let program = fs::read_to_string(machine.node("24.24.0/bin/node")).unwrap();
    assert_eq!(program, "program 24.24.0");
}

#[test]
fn a_damaged_version_is_got_again() {
    let machine = Machine::new();
    machine.with_node("24.24.0");
    fs::write(machine.node("24.24.0/bin/node"), "damaged").unwrap();
    machine.asked();
    assert_eq!(used(&machine.with_node("24.24.0")), Some("24.24.0"));
    assert_eq!(machine.asked().len(), 2);
    let program = fs::read_to_string(machine.node("24.24.0/bin/node")).unwrap();
    assert_eq!(program, "program 24.24.0");
}

/// Each package manager comes through npm, so without it a version is of no use.
#[test]
fn a_version_without_a_working_npm_is_got_again() {
    let damages: [fn(PathBuf); 3] = [
        |npm| fs::remove_file(npm).unwrap(),
        |npm| fs::write(npm, "damaged").unwrap(),
        |npm| fs::remove_file(npm.ancestors().nth(5).unwrap().join("bin/npm")).unwrap(),
    ];
    for (at, damage) in damages.into_iter().enumerate() {
        let machine = Machine::new();
        machine.with_node("24.24.0");
        damage(machine.node(&format!("24.24.0/{NPM}")));
        machine.asked();
        assert_eq!(used(&machine.with_node("24.24.0")), Some("24.24.0"));
        assert_eq!(machine.asked().len(), 2, "{at}");
        let npm = fs::read_to_string(machine.node("24.24.0/bin/npm")).unwrap();
        assert_eq!(npm, "npm of this version");
        // It is good again, so nobody is asked.
        machine.with_node("24.24.0");
        assert!(machine.asked().is_empty());
    }
}

/// 200 MiB are left beyond the reserve: enough for the rest of this build, and too little for one more Node.js.
#[test]
fn an_update_that_has_no_room_waits_and_the_build_goes_on() {
    let machine = Machine::new();
    machine.nodejs.versions.replace(vec!["24.11.1"]);
    machine.with_node("24");
    machine.nodejs.versions.replace(vec!["24.11.1", "24.24.0"]);
    machine.looked("24", DAY, true);
    machine.steps.replace(WITH.into());
    machine.steps.borrow_mut()[2] = "echo 5320 > ../../../free";
    let status = machine.build(|work| work.frontend = Some(frontend("24")));
    assert_eq!(used(&status), Some("24.11.1"), "{:?}", machine.log());
    let line = "Could not look for a newer Node.js: the disk has too little room for it. This build uses 24.11.1.";
    assert!(machine.log().iter().any(|said| said == line), "{:?}", machine.log());
    assert!(status.build.unwrap().release.is_some());
}

#[test]
fn the_time_of_the_first_step_has_getting_node_in_it() {
    let took = |status: &JobStatus| {
        let steps = &status.build.as_ref().unwrap().steps;
        let mut steps = steps.iter().filter(|step| step.step == JobStep::InstallingFrontend);
        let ms = steps.next().map(|step| step.ms);
        assert_eq!(steps.count(), 0);
        ms
    };
    let machine = Machine::new();
    machine.nodejs.slow.set(Duration::from_millis(200));
    let status = machine.with_node("24");
    assert_eq!(status.problem, None);
    // The list and the program.
    assert!(took(&status) >= Some(400), "{:?}", took(&status));

    let machine = Machine::new();
    machine.nodejs.slow.set(Duration::from_millis(200));
    machine.nodejs.silent.set(true);
    let status = machine.with_node("24");
    assert_eq!(status.problem, Some(JobProblem::NodeSource));
    assert!(took(&status) >= Some(200), "{:?}", took(&status));
}

#[test]
fn a_full_disk_is_no_reason_of_the_network() {
    let machine = Machine::new();
    machine.nodejs.full.set(true);
    assert_eq!(machine.with_node("24").problem, Some(JobProblem::NodeNotSaved));

    // Enough to begin, and too little once the code and its packages are there.
    let machine = Machine::new();
    machine.steps.replace(WITH.into());
    machine.steps.borrow_mut()[2] = "echo 5300 > ../../../free";
    let status = machine.build(|work| work.frontend = Some(frontend("24")));
    assert_eq!(status.problem, Some(JobProblem::DiskSpace));
    assert_eq!(status.space.unwrap().needed, (5 * 1024 + 300) * MIB);
    assert!(!machine.calls.borrow().iter().any(|call| call.contains(".tar.xz")));
}

#[test]
fn versions_that_no_build_used_go_and_the_others_stay() {
    let machine = Machine::new();
    machine.with_node("22");
    machine.with_node("24");
    let about = machine.node("22.24.0.json");
    let old = |days: u64| {
        let mut whole: serde_json::Value = serde_json::from_slice(&fs::read(&about).unwrap()).unwrap();
        whole["used"] = (super::super::super::now().as_secs() - days * DAY).into();
        fs::write(&about, whole.to_string()).unwrap();
        machine.looked("22", days * DAY, true);
        tidy(&machine, machine.dir.path()).unwrap();
    };
    old(13);
    assert!(machine.node("22.24.0").is_dir());
    fs::create_dir(machine.node("new")).unwrap();
    old(14);
    let mut left = machine.left("node");
    left.sort();
    assert_eq!(left, ["24.24.0", "24.24.0.json", "look-24.json"]);
}
