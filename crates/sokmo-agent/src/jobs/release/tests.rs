use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime};

use flate2::{Compression, write::GzEncoder};
use sokmo_engine::job::{JobAnswer, JobLimits, JobRequest, JobState, JobStep};

use super::super::finish::Cleanup;
use super::super::restore::tests::{file_key, status};
use super::super::stream::Ended;
use super::super::tests::CLOCK;
use super::super::upload::tests::{Act, Storage};
use super::super::{Lane, unit_args};
use super::entry::{Entry, Kind};
use super::pack::{Fault, Packed};
use super::*;
use crate::host::Room;
use crate::kept_answers::keep;
use crate::registry::Record;

mod hostile;
mod packing;

const ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";
const OTHER: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ac";
const FOLDER: &str = "4f2a9c1-12";
const MOST: (u32, u64) = (10_000, 1 << 30);
const GIB: u64 = 1 << 30;

/// The folder of a site with one release.
struct Site(tempfile::TempDir);

impl Site {
    fn new() -> Self {
        let site = Self(tempfile::tempdir().unwrap());
        fs::create_dir_all(site.release()).unwrap();
        for (path, text) in [
            (".sokmo-release", "4f2a9c1-12\n"),
            (".sokmo-built-with", "PHP 8.5.14\n"),
            ("artisan", "artisan"),
            ("public/index.php", "index"),
        ] {
            site.file(path, text);
        }
        site
    }

    fn base(&self) -> &Path {
        self.0.path()
    }

    fn release(&self) -> PathBuf {
        self.base().join("releases").join(FOLDER)
    }

    fn file(&self, path: &str, text: &str) {
        let path = self.release().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn pack(&self) -> Result<(Vec<u8>, Packed), Fault> {
        let mut bytes = Vec::new();
        let packed = pack::pack(&self.release(), &mut bytes, MOST)?;
        Ok((bytes, packed))
    }
}

#[expect(deprecated)]
fn new_key() -> age::x25519::Identity {
    age::x25519::Identity::generate()
}

/// Text that does not pack well.
fn noise(length: usize) -> String {
    let mut state = 7_u64;
    let mut next = || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        char::from(b'a' + (state >> 59) as u8 % 26)
    };
    (0..length).map(|_| next()).collect()
}

fn gzip(plain: &[u8]) -> Vec<u8> {
    let mut packed = GzEncoder::new(Vec::new(), Compression::new(1));
    packed.write_all(plain).unwrap();
    packed.finish().unwrap()
}

fn plain(packed: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    flate2::read::GzDecoder::new(packed).read_to_end(&mut plain).unwrap();
    plain
}

fn names(packed: &[u8]) -> Vec<String> {
    let plain = plain(packed);
    let mut left = &plain[..];
    let mut names = Vec::new();
    while let Some(entry) = Entry::read(&mut left).unwrap() {
        if let Kind::File(size) = entry.kind {
            left = &left[size as usize + entry::padding(size)..];
        }
        names.push(entry.path.to_str().unwrap().into());
    }
    names
}

fn copy(packed: Packed) -> ReleaseCopy {
    ReleaseCopy {
        folder: FOLDER.into(),
        sha256: "0".repeat(64),
        bytes: 1,
        files: packed.files,
        unpacked: packed.unpacked,
    }
}

fn check_it(bytes: &[u8], packed: Packed) -> Result<(), JobProblem> {
    check::check(&mut &*bytes, &copy(packed))
}

/// As the deploy does it.
fn unpack(bytes: &[u8]) -> tempfile::TempDir {
    let out = tempfile::tempdir().unwrap();
    let file = out.path().with_extension("tar.gz");
    fs::write(&file, bytes).unwrap();
    let mut tar = Command::new("tar");
    tar.arg("-xzf").arg(&file).arg("-C").arg(out.path());
    assert!(tar.status().unwrap().success());
    fs::remove_file(file).unwrap();
    out
}

fn record(asleep: bool) -> Record {
    Record {
        site: crate::tests::spec(7),
        user: "site_7".into(),
        uid: 1240,
        installed: BTreeMap::new(),
        coming: BTreeMap::new(),
        asleep,
    }
}

/// A server with site 7, and real folders for jobs and releases.
struct Server {
    dir: tempfile::TempDir,
    asleep: Cell<bool>,
    /// Somebody wakes the site after so many looks at it.
    wakes: Cell<Option<u32>>,
    removing: Cell<bool>,
    live: RefCell<&'static str>,
    room: Cell<Room>,
    state: Cell<&'static str>,
    /// The folders that somebody asked for.
    made: RefCell<Vec<PathBuf>>,
    calls: RefCell<Vec<String>>,
}

impl Server {
    fn new() -> Self {
        CLOCK.set(Some(Duration::from_millis(0x019b_4d3c_7a00)));
        let dir = tempfile::tempdir().unwrap();
        for folder in ["jobs", "pipes", "builds/ready"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        Self {
            dir,
            asleep: Cell::new(true),
            wakes: Cell::default(),
            removing: Cell::default(),
            live: RefCell::new("releases/4f2a9c1-12\n"),
            room: Cell::new(Room {
                size: 40 * GIB,
                free: 30 * GIB,
                files: Some(1_000_000),
            }),
            state: Cell::new("inactive"),
            made: RefCell::default(),
            calls: RefCell::default(),
        }
    }

    fn jobs(&self) -> Jobs<'_, Self> {
        Jobs {
            host: self,
            lane: Lane::Jobs,
            dir: self.dir.path().join("jobs"),
            pipes: self.dir.path().join("pipes"),
            lock: self.dir.path().join("lock"),
        }
    }

    /// The names below `ready`, with those in each folder.
    fn ready(&self) -> Vec<String> {
        let ready = self.dir.path().join("builds/ready");
        let mut names = Vec::new();
        for folder in fs::read_dir(&ready).unwrap() {
            let folder = folder.unwrap().path();
            names.push(folder.strip_prefix(&ready).unwrap().to_str().unwrap().to_owned());
            for file in fs::read_dir(&folder).unwrap() {
                let file = file.unwrap().path();
                names.push(file.strip_prefix(&ready).unwrap().to_str().unwrap().to_owned());
            }
        }
        names
    }

    /// Sends what this shell prints, and ends the job as its unit does.
    fn send(&self, script: &str, args: &[&str], upload: &Upload) -> Result<JobStatus> {
        let mut status = self.begin(JobKind::SendRelease);
        let jobs = self.jobs();
        let owner = record(false).site.owner;
        let problem = jobs.send_release(&mut status, (7, &owner), upload, |_, _| {
            // A deploy that ends now.
            self.live.replace("releases/another-13\n");
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script, "sh"]).args(args);
            command
        })?;
        self.end(status, problem)
    }

    fn begin(&self, kind: JobKind) -> JobStatus {
        let mut status = status(ID);
        status.kind = kind;
        status.step = match kind {
            JobKind::SendRelease => JobStep::SendingRelease,
            _ => JobStep::TakingRelease,
        };
        self.jobs().write(&mut status).unwrap();
        status
    }

    fn end(&self, mut status: JobStatus, problem: Option<JobProblem>) -> Result<JobStatus> {
        let state = match problem {
            Some(_) => JobState::Failed,
            None => JobState::Succeeded,
        };
        self.jobs().end(&mut status, state, problem)?;
        Ok(status)
    }

    fn take(&self, object: &Sealed) -> Result<JobStatus> {
        let mut status = self.begin(JobKind::TakeRelease);
        let (owner, download) = (record(false).site.owner, object.download());
        let problem =
            self.jobs()
                .take_release(&mut status, (7, &owner), &object.release, &download, |download, got| {
                    Object::new(download, got).waiting(&[])
                })?;
        self.end(status, problem)
    }
}

impl Host for Server {
    fn lock_dir(&self) -> PathBuf {
        panic!("A copy takes no lock of a site");
    }

    fn check_home(&self, _: &str, _: u32, _: u32, _: bool) -> Result<()> {
        Ok(())
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.removing.get() && path == registry::removing(7))
    }

    fn private_folder(&self, path: &str) -> Result<()> {
        self.made.borrow_mut().push(path.into());
        Ok(fs::create_dir_all(path)?)
    }

    fn room(&self, folder: &str) -> Result<Room> {
        assert!(folder.ends_with("/builds/ready"), "{folder}");
        Ok(self.room.get())
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        if path != registry::path(7) {
            return Ok(None);
        }
        if let Some(looks) = self.wakes.get() {
            self.wakes.set(looks.checked_sub(1));
            self.asleep.set(looks > 0);
        }
        Ok(Some(serde_json::to_string(&record(self.asleep.get()))?))
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        Ok(match (program, args[0]) {
            ("/usr/bin/getent", "passwd") if args.len() == 2 => {
                "site_7:x:1240:1240::/home/site_7:/usr/sbin/nologin".into()
            }
            ("/usr/bin/getent", "passwd") => String::new(),
            ("/usr/bin/getent", "group") => "site_7:x:1240:".into(),
            ("/usr/bin/id", _) => "site_7 sokmo-sites".into(),
            ("/usr/sbin/runuser", _) if args[3] == "/usr/bin/readlink" => self.live.borrow().to_string(),
            ("/usr/bin/timeout", _) if args.contains(&"show") => format!("{}\n", self.state.get()),
            ("/usr/bin/systemd-run", _) => {
                self.state.set("active");
                let pipe = self.dir.path().join("pipes").join(args.last().unwrap());
                std::thread::spawn(move || fs::read(pipe));
                String::new()
            }
            _ => anyhow::bail!("unexpected {program} {args:?}"),
        })
    }
}

/// A release in storage, and what the panel knows about it.
struct Sealed {
    object: Vec<u8>,
    key: String,
    release: ReleaseCopy,
}

impl Sealed {
    fn new(packed: &[u8], about: Packed) -> Self {
        let (object, key) = super::super::restore::tests::seal(packed);
        let release = ReleaseCopy {
            sha256: build::hex(Sha256::digest(packed)),
            bytes: packed.len() as u64,
            ..copy(about)
        };
        Self { object, key, release }
    }

    fn good() -> Self {
        let site = Site::new();
        site.file("large", &noise(200_000));
        let (bytes, packed) = site.pack().unwrap();
        Self::new(&bytes, packed)
    }

    fn download(&self) -> Download {
        use base64::{Engine, prelude::BASE64_STANDARD};
        Download {
            url: format!("data:;base64,{}", BASE64_STANDARD.encode(&self.object)),
            bytes: self.object.len() as u64,
            file_key: self.key.clone(),
        }
    }
}

/// Prints the file of the first argument, as the packing of a release does, and says what the second one is.
const PRINT: &str = r#"cat "$1"; printf %s "$2" >&2"#;

#[test]
fn a_release_goes_from_one_server_to_the_other() {
    let site = Site::new();
    site.file("large", &noise(6 << 20));
    site.file(".env", "planted");
    let (bytes, packed) = site.pack().unwrap();
    let file = site.base().join("packed");
    fs::write(&file, &bytes).unwrap();
    let (source, team, storage) = (Server::new(), new_key(), Storage::new([]));
    let upload = storage.upload(&team.to_public().to_string(), 9);
    let (code, line) = pack::say(Ok(packed));
    assert_eq!(code, 0);
    let sent = source.send(PRINT, &[file.to_str().unwrap(), &line], &upload).unwrap();
    assert_eq!((sent.state, sent.problem), (JobState::Succeeded, None));
    keep("job-status.release-sent", &JobAnswer::Job(sent.clone()));
    let object = storage.object();
    assert_eq!(sent.bytes, object.len() as u64);
    // The one that was live when the job began, also after a deploy meanwhile.
    let release = sent.release_copy.unwrap();
    assert!(release.valid() && release.folder == FOLDER);
    assert_eq!(release.sha256, build::hex(Sha256::digest(&bytes)));
    assert_eq!(source.ready(), [""; 0]);

    let destination = Server::new();
    let key = file_key(&team, &object);
    let taken = destination
        .take(&Sealed {
            object,
            key,
            release: release.clone(),
        })
        .unwrap();
    keep("job-status.release-taken", &JobAnswer::Job(taken.clone()));
    assert_eq!((taken.problem, taken.release_copy), (None, Some(release)));
    assert_eq!(destination.ready(), [ID.to_owned(), format!("{ID}/{RELEASE}")]);
    // Nothing is switched, linked or started.
    assert_eq!(destination.calls.take(), [""; 0]);
    let taken = destination.dir.path().join("builds/ready").join(ID).join(RELEASE);
    assert_eq!(fs::metadata(&taken).unwrap().mode() & 0o7777, 0o600);
    let bytes = fs::read(taken).unwrap();
    let out = unpack(&bytes);
    assert_eq!(fs::read_to_string(out.path().join("large")).unwrap(), noise(6 << 20));
    assert!(!out.path().join(".env").exists());
    build::drop_release(&destination.dir.path().join("builds"), ID).unwrap();
    assert_eq!(destination.ready(), [""; 0]);
}

#[test]
fn a_release_that_cannot_be_sent_says_why_and_storage_has_no_end_of_it() {
    let team = new_key().to_public().to_string();
    let send = |live: &'static str, script: &str, act: Act| {
        let (server, storage) = (Server::new(), Storage::new([act]));
        server.live.replace(live);
        let sent = server.send(script, &[], &storage.upload(&team, 9));
        (sent, storage.object().len())
    };
    let live = "releases/4f2a9c1-12\n";
    let (sent, size) = send(live, "echo release; printf '1 2' >&2", Act::Accept);
    assert!(sent.unwrap().release_copy.is_some() && size > 0);

    for (live, script, act, problem, place) in [
        ("", "echo x", Act::Accept, JobProblem::NoLiveRelease, None),
        (
            "/home/site_7/shop\n",
            "echo x",
            Act::Accept,
            JobProblem::NoLiveRelease,
            None,
        ),
        (
            live,
            "echo x; printf config/a >&2; exit 11",
            Act::Accept,
            JobProblem::ReleaseChanged,
            Some("config/a"),
        ),
        (
            live,
            "echo x; printf config/a >&2; exit 13",
            Act::Accept,
            JobProblem::ReleaseUnsafe,
            Some("config/a"),
        ),
        (
            live,
            "echo x; printf planted >&2; exit 1",
            Act::Accept,
            JobProblem::ReleaseUnreadable,
            None,
        ),
        (
            live,
            "echo x; printf '1 2' >&2",
            Act::Answer(403),
            JobProblem::UploadRefused,
            None,
        ),
    ] {
        let (sent, size) = send(live, script, act);
        let sent = sent.unwrap();
        assert_eq!(
            (sent.state, sent.problem),
            (JobState::Failed, Some(problem)),
            "{script}"
        );
        assert_eq!(
            (sent.release_copy, sent.in_the_way.as_deref(), size),
            (None, place, 0),
            "{script}"
        );
    }
    // What was stopped from outside is no fault of the release. `job finish` finds the reason.
    for script in ["echo x; kill -9 $$", "echo x; exit 143"] {
        let (sent, size) = send(live, script, Act::Accept);
        assert!(sent.is_err() && size == 0, "{script}");
    }
}

#[test]
fn a_packed_release_over_the_limit_is_not_sent_to_its_end() {
    let print = |most| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "head -c 300000 /dev/zero; printf '1 2' >&2"]);
        let mut out = Vec::new();
        let sent = send(command, FOLDER.into(), &mut out, most, &mut || Ok(())).unwrap();
        (sent, out.len())
    };
    let (sent, size) = print(300_000);
    assert_eq!((sent.unwrap().bytes, size), (300_000, 300_000));
    let (sent, size) = print(299_999);
    assert!(sent == Err((JobProblem::TooLarge, None)) && size < 300_000);
}

#[test]
fn only_a_whole_release_gets_its_name() {
    let good = Server::new();
    assert_eq!(good.take(&Sealed::good()).unwrap().problem, None);

    let damaged = JobProblem::BackupDamaged;
    type Edit = fn(&mut Sealed);
    let cases: [(Edit, JobProblem); 9] = [
        (|sealed| sealed.object.truncate(100_000), damaged),
        (|sealed| sealed.object.truncate(10), damaged),
        (|sealed| sealed.object[100_000] ^= 1, damaged),
        (|sealed| sealed.key = "00".repeat(16), JobProblem::BackupKey),
        (|sealed| sealed.release.sha256 = "0".repeat(64), damaged),
        (|sealed| sealed.release.bytes -= 1, damaged),
        (|sealed| sealed.release.bytes += 1, damaged),
        (|sealed| sealed.release.files -= 1, damaged),
        (
            |sealed| {
                let plain = [
                    &Entry {
                        path: "../outside".into(),
                        mode: 0o644,
                        changed: 0,
                        kind: Kind::File(0),
                    }
                    .header()[..],
                    &entry::END,
                ]
                .concat();
                *sealed = Sealed::new(&gzip(&plain), Packed { files: 1, unpacked: 0 });
            },
            JobProblem::ReleaseUnsafe,
        ),
    ];
    for (number, (edit, problem)) in cases.into_iter().enumerate() {
        let (server, mut sealed) = (Server::new(), Sealed::good());
        edit(&mut sealed);
        let taken = server.take(&sealed).unwrap();
        assert_eq!(
            (taken.state, taken.problem),
            (JobState::Failed, Some(problem)),
            "{number}"
        );
        assert_eq!((taken.release_copy, server.ready()), (None, Vec::new()), "{number}");
    }
}

#[test]
fn a_full_disk_ends_it_before_and_while_it_writes() {
    let sealed = Sealed::good();
    let room = Server::new().room.get();
    let needed = build::reserve(&room) + 2 * sealed.release.bytes + sealed.release.unpacked;
    let with = |free, files| {
        let server = Server::new();
        server.room.set(Room {
            free,
            files: Some(files),
            ..room
        });
        let taken = server.take(&sealed).unwrap();
        assert_eq!(server.ready().is_empty(), taken.problem.is_some());
        (taken.problem, taken.space.map(|space| (space.needed, space.free)))
    };
    // Here a folder and a file, and in the deploy another folder, the file once more and its marks.
    let files = u64::from(sealed.release.files) + 100;
    assert_eq!(with(needed, files), (None, None));
    assert_eq!(
        with(needed - 1, files),
        (Some(JobProblem::DiskSpace), Some((needed, needed - 1)))
    );
    assert_eq!(with(needed, files - 1), (Some(JobProblem::DiskFiles), None));

    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (server, got, download) = (Server::new(), Got::default(), sealed.download());
    let mut status = server.begin(JobKind::TakeRelease);
    let object = Object::new(&download, &got).waiting(&[]);
    let mut out = Summed::new(Full, sealed.release.bytes);
    let error = server
        .jobs()
        .fetch(&mut status, object, download.key().unwrap(), &got, &mut out);
    assert_eq!(
        error.unwrap_err().downcast::<JobProblem>().unwrap(),
        JobProblem::DiskSpace
    );
}

#[test]
fn a_site_that_wakes_or_goes_meanwhile_gets_no_release() {
    for looks in [0, 1] {
        let server = Server::new();
        server.wakes.set(Some(looks));
        let taken = server.take(&Sealed::good()).unwrap();
        assert_eq!(
            (taken.problem, server.ready()),
            (Some(JobProblem::SiteChanged), Vec::new()),
            "{looks}"
        );
    }
    let server = Server::new();
    server.removing.set(true);
    assert_eq!(
        server.take(&Sealed::good()).unwrap().problem,
        Some(JobProblem::SiteChanged)
    );
}

fn request(id: &str, work: JobWork) -> Vec<u8> {
    let limits = match work {
        JobWork::SendRelease { .. } => JobLimits::SEND_RELEASE,
        _ => JobLimits::TAKE_RELEASE,
    };
    let request = JobRequest {
        id: id.into(),
        work,
        limits,
    };
    serde_json::to_vec(&request).unwrap()
}

fn taking(owner: &str) -> JobWork {
    JobWork::TakeRelease {
        site: 7,
        owner: owner.into(),
        release: ReleaseCopy {
            bytes: 5,
            ..copy(Packed { files: 1, unpacked: 1 })
        },
        download: Download {
            url: "https://s3.example.com/a?planted".into(),
            bytes: 9,
            file_key: "0a".repeat(16),
        },
    }
}

fn sending(owner: &str, recipient: &str) -> JobWork {
    JobWork::SendRelease {
        site: 7,
        owner: owner.into(),
        upload: Upload {
            recipient: recipient.into(),
            url: "https://s3.example.com/a?uploadId=planted".into(),
            part_mib: 16,
            signatures: vec!["a".repeat(64)],
        },
    }
}

#[test]
fn a_job_begins_only_for_the_right_site() {
    let (owner, key) = (record(false).site.owner, new_key().to_public().to_string());
    let start = |edit: &dyn Fn(&Server), work: JobWork| {
        let server = Server::new();
        edit(&server);
        let started = server
            .jobs()
            .start(&request(ID, work))
            .map_err(|error| error.to_string());
        assert_eq!(server.state.get() == "active", started.is_ok());
        started.map(|_| ())
    };
    let changed = || Err(JobProblem::SiteChanged.to_string());
    assert_eq!(start(&|_| {}, taking(&owner)), Ok(()));
    let awake = |server: &Server| server.asleep.set(false);
    assert_eq!(
        start(&awake, taking(&owner)),
        Err("Put this site to sleep first.".into())
    );
    assert_eq!(start(&|_| {}, taking("somebody")), changed());
    assert_eq!(start(&|server| server.removing.set(true), taking(&owner)), changed());
    // The source can be awake or asleep.
    assert_eq!(start(&awake, sending(&owner, &key)), Ok(()));
    assert_eq!(start(&|_| {}, sending(&owner, &key)), Ok(()));
    assert_eq!(start(&|_| {}, sending("somebody", &key)), changed());
    let wrong = format!("age1{}", "q".repeat(58));
    assert_eq!(
        start(&|_| {}, sending(&owner, &wrong)),
        Err("Invalid public key".into())
    );

    // As an agent before 0.24 answers to these two.
    let text = String::from_utf8(request(ID, taking(&owner))).unwrap();
    let error = Server::new()
        .jobs()
        .start(text.replace("take_release", "a_newer_kind").as_bytes());
    assert_eq!(error.unwrap_err().to_string(), "Invalid job request");
}

#[test]
fn the_same_job_runs_once_and_two_do_not_run_at_once() {
    let (server, owner) = (Server::new(), record(false).site.owner);
    let started = |id: &str| server.jobs().start(&request(id, taking(&owner))).unwrap();
    let runs = || {
        server
            .calls
            .borrow()
            .iter()
            .filter(|call| call.contains("systemd-run"))
            .count()
    };
    assert!(matches!(started(ID), JobAnswer::Job(status) if status.state == JobState::Running));
    assert_eq!(started(OTHER), JobAnswer::Busy { running: ID.into() });
    assert!(matches!(started(ID), JobAnswer::Job(status) if status.state == JobState::Running));
    assert_eq!(runs(), 1);

    // The same again after its end keeps the release and changes nothing.
    server.take(&Sealed::good()).unwrap();
    server.state.set("inactive");
    let before = server.ready();
    assert!(matches!(started(ID), JobAnswer::Job(status) if status.state == JobState::Succeeded));
    assert_eq!((server.ready(), runs()), (before, 1));
    let calls = server.calls.take().concat();
    assert!(!calls.contains("planted") && !calls.contains("s3."), "{calls}");
    let kept = fs::read_to_string(server.dir.path().join(format!("jobs/{ID}.json"))).unwrap();
    assert!(
        !kept.contains("http") && !kept.contains("planted") && !kept.contains(&"0a".repeat(16)),
        "{kept}"
    );
}

#[test]
fn a_cut_at_any_step_leaves_no_release() {
    let steps: [fn(&Path); 3] = [
        |_| {},
        |folder| fs::create_dir(folder).unwrap(),
        |folder| {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join(RELEASE), "half").unwrap();
        },
    ];
    for (number, step) in steps.into_iter().enumerate() {
        for finished in [true, false] {
            let server = Server::new();
            let mut status = server.begin(JobKind::TakeRelease);
            step(&server.dir.path().join("builds/ready").join(format!("{ID}.part")));
            // A job of somebody else stays as it is.
            let other = server.dir.path().join("builds/ready").join(OTHER);
            fs::create_dir(&other).unwrap();
            if finished {
                // `job finish` runs when the unit ended for any reason.
                let problem = Some(JobProblem::Interrupted);
                let jobs = server.jobs();
                jobs.end_with(&mut status, JobState::Failed, problem, Cleanup::Unit)
                    .unwrap();
            }
            // After a power cut nobody called it. The next question does the same.
            let JobAnswer::Job(status) = server.jobs().status(ID).unwrap() else {
                panic!("{number}");
            };
            assert_eq!(
                (status.state, status.problem),
                (JobState::Failed, Some(JobProblem::Interrupted))
            );
            assert_eq!(server.ready(), [OTHER], "{number}");
        }
    }
}

#[test]
fn what_cannot_be_removed_keeps_no_result_back() {
    use std::os::unix::fs::PermissionsExt;
    let server = Server::new();
    let status = server.begin(JobKind::TakeRelease);
    let ready = server.dir.path().join("builds/ready");
    let part = format!("{ID}.part");
    fs::create_dir(ready.join(&part)).unwrap();
    fs::set_permissions(&ready, fs::Permissions::from_mode(0o500)).unwrap();
    let ended = server.end(status, Some(JobProblem::DownloadFailed));
    fs::set_permissions(&ready, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(ended.unwrap().state, JobState::Failed);
    assert_eq!(server.ready(), [part]);
}

#[test]
fn a_build_that_waits_under_the_same_id_stays() {
    let waits = |server: &Server| {
        let folder = server.dir.path().join("builds/ready").join(ID);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(RELEASE), "a build").unwrap();
    };
    let build = |server: &Server| {
        assert_eq!(server.ready(), [ID.to_owned(), format!("{ID}/{RELEASE}")]);
        let file = server.dir.path().join("builds/ready").join(ID).join(RELEASE);
        assert_eq!(fs::read_to_string(file).unwrap(), "a build");
    };
    let server = Server::new();
    waits(&server);
    let error = server.jobs().start(&request(ID, taking(&record(false).site.owner)));
    assert!(
        error
            .unwrap_err()
            .to_string()
            .starts_with("A release waits here under this ID already.")
    );
    assert_eq!(server.state.get(), "inactive");
    build(&server);

    // It came after the job began: the job can fail in any way and never replaces or removes it.
    let server = Server::new();
    waits(&server);
    assert!(server.take(&Sealed::good()).is_err());
    let status = server.jobs().read(ID).unwrap().unwrap();
    server.end(status, Some(JobProblem::Interrupted)).unwrap();
    build(&server);
    server.room.set(Room {
        free: 0,
        ..server.room.get()
    });
    let taken = server.take(&Sealed::good()).unwrap();
    assert_eq!(taken.problem, Some(JobProblem::DiskSpace));
    build(&server);
}

#[test]
fn only_a_release_that_comes_needs_the_folder_of_builds() {
    let (owner, key) = (record(false).site.owner, new_key().to_public().to_string());
    let made = |work: JobWork| {
        let server = Server::new();
        fs::remove_dir_all(server.dir.path().join("builds")).unwrap();
        server.jobs().start(&request(ID, work)).unwrap();
        let made = server.made.take();
        let names = made
            .iter()
            .map(|path| path.strip_prefix(server.dir.path()).unwrap().to_owned());
        names.collect::<Vec<_>>()
    };
    assert_eq!(made(taking(&owner)), [Path::new("builds"), Path::new("builds/ready")]);
    assert!(made(sending(&owner, &key)).is_empty());
}

#[test]
fn a_release_that_nobody_took_goes_after_a_day() {
    let server = Server::new();
    let root = server.dir.path().join("builds");
    for (id, hours) in [(ID, 25), (OTHER, 23)] {
        let folder = root.join("ready").join(id);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(RELEASE), "x").unwrap();
        let made = SystemTime::now() - Duration::from_secs(hours * 60 * 60);
        File::open(&folder).unwrap().set_modified(made).unwrap();
    }
    build::forget_ready(&root).unwrap();
    assert_eq!(server.ready(), [OTHER.to_owned(), format!("{OTHER}/{RELEASE}")]);
    // `updates look` does it on servers that never had one.
    build::forget_ready(&root.join("nothing")).unwrap();
}

#[test]
fn a_unit_reads_homes_only_to_send_and_writes_releases_only_to_take() {
    let args = |work| {
        let request: JobRequest = serde_json::from_slice(&request(ID, work)).unwrap();
        request.validate().unwrap();
        unit_args(&request, Path::new("/var/lib/sokmo/jobs"))
    };
    let has = |args: &[String], limits: &[&str]| {
        for limit in limits {
            assert!(args.contains(&format!("--property={limit}")), "{limit}");
        }
        assert!(!args.concat().contains("planted"));
    };
    let strict = [
        "ProtectSystem=strict",
        "RuntimeMaxSec=3600",
        "MemoryMax=512M",
        "TasksMax=32",
    ];
    let send = args(sending("owner-7", &new_key().to_public().to_string()));
    has(&send, &strict);
    has(
        &send,
        &[
            "ProtectHome=read-only",
            "ReadWritePaths=/var/lib/sokmo/jobs",
            "LimitFSIZE=1M",
        ],
    );
    let take = args(taking("owner-7"));
    has(&take, &strict);
    has(
        &take,
        &[
            "ProtectHome=yes",
            "ReadWritePaths=/var/lib/sokmo/jobs /var/lib/sokmo/builds/ready",
            "LimitFSIZE=1024M",
        ],
    );
}
