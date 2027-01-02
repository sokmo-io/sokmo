use super::upload::tests::{Act, Storage};
use super::*;
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{Receiver, channel};

use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::job::{JobKind, JobLimits, MAX_OUTPUT_LINES, OldPhp};
use sokmo_engine::php::PhpVersion;
use sokmo_engine::restore::Download;

use crate::kept_answers::keep;
use crate::listen::{self, Hear};

mod dumps;
mod packages;
mod restore_problems;
pub(super) mod sweep;

thread_local! {
    pub(super) static CLOCK: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Stands in for systemd and the database programs. `systemd-run` reads the pipe as the unit would.
struct Server {
    calls: RefCell<Vec<String>>,
    state: Cell<&'static str>,
    owned: Cell<bool>,
    missing: Cell<bool>,
    mariadb: Cell<bool>,
    starts: Cell<bool>,
    cgroup: RefCell<String>,
    memory_events: Cell<&'static str>,
    pipes: PathBuf,
    received: RefCell<Option<Receiver<Vec<u8>>>>,
    /// Reading the sites fails, and with it putting one back.
    damaged: Cell<bool>,
    mysql_down: Cell<bool>,
    postgres_down: Cell<bool>,
    neighbour: Cell<bool>,
    shuts_down: Cell<bool>,
    /// What the next apt or dpkg does, for a shell.
    apt: Cell<&'static str>,
}

impl Host for Server {
    fn lock_dir(&self) -> PathBuf {
        self.pipes.parent().unwrap().into()
    }

    fn records(&self) -> Result<Vec<crate::registry::Record>> {
        ensure!(!self.damaged.get(), "Invalid registry entry");
        Ok(Vec::new())
    }

    fn entries(&self) -> Result<Vec<(String, Result<crate::registry::Record>)>> {
        self.records()?;
        let unreadable = || {
            (
                crate::registry::path(7),
                Err(anyhow::anyhow!("Cannot read the record for site 7")),
            )
        };
        Ok(self.neighbour.get().then(unreadable).into_iter().collect())
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(match path {
            "/proc/self/cgroup" => Some(self.cgroup.borrow().clone()),
            "/usr/lib/os-release" => Some("VERSION_CODENAME=noble\n".into()),
            "/var/lib/sokmo/role.json" => None,
            _ if path.starts_with(crate::registry::DIR) => None,
            "/var/lib/sokmo/database.json" if self.mariadb.get() => {
                Some(r#"{"kind":"mariadb","version":"12.3"}"#.into())
            }
            "/var/lib/sokmo/database.json" => Some(r#"{"kind":"mysql","version":"9.7"}"#.into()),
            _ if path.starts_with("/sys/fs/cgroup/system.slice/sokmo-job-")
                && path.ends_with(".service/memory.events") =>
            {
                Some(self.memory_events.get().to_owned())
            }
            _ => bail!("unexpected {path}"),
        })
    }

    fn packages(&self, program: &str, args: &[&str], hear: Hear) -> Result<(bool, String)> {
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        listen::run(Command::new("/bin/sh").args(["-c", self.apt.take()]), hear)
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        sweep::simulate_delay(program, args, input)?;
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        Ok(match (program, args[0]) {
            ("/usr/bin/dpkg-query", "-W") => "php-common\tok\n".into(),
            ("/usr/bin/pg_lsclusters", "--no-header") => String::new(),
            ("/usr/bin/timeout", _) if args[2] == SYSTEMCTL => self.exec(SYSTEMCTL, &args[3..])?,
            (SYSTEMCTL, "show") if self.state.get() == "unavailable" => bail!("No answer from systemd"),
            (SYSTEMCTL, "show") if self.state.get() == "timeout" => {
                return Err(io::Error::from(ErrorKind::TimedOut).into());
            }
            (SYSTEMCTL, "show") => format!("{}\n", self.state.get()),
            (SYSTEMCTL, "is-system-running") => {
                let state = if self.shuts_down.get() { "stopping" } else { "running" };
                format!("{state}\n")
            }
            (SYSTEMCTL, "stop") => {
                self.state.set("inactive");
                String::new()
            }
            ("/usr/bin/systemd-run", _) => {
                ensure!(self.starts.get(), "no unit");
                self.state.set("active");
                let pipe = self.pipes.join(args.last().unwrap());
                let (send, receive) = channel();
                std::thread::spawn(move || send.send(fs::read(pipe).unwrap()));
                self.received.replace(Some(receive));
                String::new()
            }
            ("/usr/bin/timeout", _) if input.starts_with(b"SELECT pg_terminate_backend") => {
                ensure!(
                    !self.damaged.get() && !self.postgres_down.get(),
                    "PostgreSQL is not up yet"
                );
                let sql = String::from_utf8_lossy(input).into_owned();
                self.calls.borrow_mut().push(sql);
                // Nothing works on it any more.
                "0\n".into()
            }
            ("/usr/bin/timeout", _) if matches!(args[2], "/usr/bin/mysql" | "/usr/bin/mariadb") => {
                let sql = String::from_utf8_lossy(input).into_owned();
                ensure!(!self.damaged.get() && !self.mysql_down.get(), "MySQL is not up yet");
                let answer = if sql.starts_with("SELECT COUNT(*) FROM information_schema.schemata") {
                    u8::from(!self.missing.get()).to_string()
                } else if sql.starts_with("SELECT 'database'") {
                    let owner = if self.owned.get() { "planted-owner" } else { "another" };
                    let row = if self.missing.get() { "" } else { "database\t\t\n" };
                    format!("{row}account\tlocalhost\tsokmo:{owner}\n")
                } else if sql.starts_with("SELECT VERSION()") {
                    "9.7.4\n".into()
                } else if sql.starts_with("SELECT 'copy'") {
                    "copy\tplanted_name_restored_20270103_040506\n".into()
                } else if sql.starts_with("SELECT 'account'") {
                    let account = "019b4d3c7a007c3e9b1a0123456789ab";
                    format!("account\t{account}\ncopy\tsokmo_restore_{account}\n")
                } else {
                    String::new()
                };
                self.calls.borrow_mut().push(sql);
                answer
            }
            ("/usr/sbin/runuser", _) | ("/usr/bin/timeout", _) if args.contains(&"/usr/bin/psql") => {
                ensure!(
                    !self.damaged.get() && !self.postgres_down.get(),
                    "PostgreSQL is not up yet"
                );
                if input.starts_with(b"SELECT COUNT(*) FROM pg_database") {
                    return Ok(u8::from(!self.missing.get()).to_string());
                }
                if input.starts_with(b"SELECT coalesce((SELECT oid FROM pg_roles") {
                    let sql = std::str::from_utf8(input)?;
                    assert!(sql.contains("rolcanlogin") && sql.contains("sokmo:planted-owner"));
                    return Ok(if self.owned.get() { "42" } else { "0" }.into());
                }
                if input.starts_with(b"SELECT count(*), count(*) FILTER") {
                    let present = !self.missing.get();
                    let owned = present && self.owned.get();
                    return Ok(format!("{}|{}\n", u8::from(present), u8::from(owned)));
                }
                assert!(input.starts_with(b"SELECT count(*)"));
                format!("{}\n", u8::from(self.owned.get() && !self.missing.get()))
            }
            _ => bail!("unexpected {program}"),
        })
    }
}

struct Fixture {
    server: Server,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        CLOCK.set(Some(Duration::from_secs(1_800_000_000)));
        let dir = tempfile::tempdir().unwrap();
        let pipes = dir.path().join("pipes");
        fs::create_dir(&pipes).unwrap();
        fs::create_dir(dir.path().join("jobs")).unwrap();
        let server = Server {
            calls: RefCell::default(),
            state: Cell::new("inactive"),
            owned: Cell::new(true),
            missing: Cell::default(),
            mariadb: Cell::default(),
            starts: Cell::new(true),
            cgroup: RefCell::default(),
            memory_events: Cell::new("oom 0\noom_kill 0\noom_group_kill 0\n"),
            pipes,
            received: RefCell::default(),
            damaged: Cell::new(false),
            mysql_down: Cell::new(false),
            postgres_down: Cell::new(false),
            neighbour: Cell::new(false),
            shuts_down: Cell::new(false),
            apt: Cell::default(),
        };
        Self { server, dir }
    }

    fn jobs(&self) -> Jobs<'_, Server> {
        Jobs {
            host: &self.server,
            lane: Lane::Jobs,
            dir: self.dir.path().join("jobs"),
            pipes: self.server.pipes.clone(),
            lock: self.dir.path().join("lock"),
        }
    }

    fn start(&self, id: &str) -> Result<JobAnswer> {
        self.jobs().start(&serde_json::to_vec(&request(id)).unwrap())
    }

    fn started(&self) -> usize {
        let calls = self.server.calls.borrow();
        calls.iter().filter(|call| call.contains("systemd-run")).count()
    }

    /// Every byte the agent keeps on disk.
    fn kept(&self) -> String {
        let mut text = String::new();
        for folder in ["jobs", "pipes"] {
            for entry in fs::read_dir(self.dir.path().join(folder)).unwrap() {
                let path = entry.unwrap().path();
                text += path.to_str().unwrap();
                text += &fs::read_to_string(path).unwrap();
            }
        }
        text
    }
}

fn id(age: Duration, last: u8) -> String {
    let made = format!("{:012x}", (now() - age).as_millis());
    format!("{}-{}-7000-8000-0000000000{last:02x}", &made[..8], &made[8..])
}

fn database() -> DatabaseIdentity {
    DatabaseIdentity {
        name: "planted_name".into(),
        owner: "planted-owner".into(),
        kind: Default::default(),
    }
}

fn request(id: &str) -> JobRequest {
    JobRequest {
        id: id.into(),
        work: JobWork::MeasureDump { database: database() },
        limits: JobLimits::STREAMED_DUMP,
    }
}

fn job(answer: JobAnswer) -> JobStatus {
    match answer {
        JobAnswer::Job(status) => status,
        other => panic!("{other:?}"),
    }
}

const NEW: Duration = Duration::ZERO;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[test]
fn the_same_id_never_runs_twice() {
    let fixture = Fixture::new();
    let id = id(NEW, 1);
    let first = fixture.start(&id).unwrap();
    keep("job-start", &first);
    let first = job(first);
    assert_eq!((first.state, first.step), (JobState::Running, JobStep::Starting));
    let received = fixture.server.received.take().unwrap().recv().unwrap();
    assert!(serde_json::from_slice::<JobRequest>(&received).unwrap() == request(&id));

    assert_eq!(job(fixture.start(&id).unwrap()), first);
    fixture.server.state.set("inactive");
    for _ in 0..2 {
        let again = job(fixture.start(&id).unwrap());
        assert_eq!(
            (again.state, again.problem),
            (JobState::Failed, Some(JobProblem::Interrupted))
        );
    }
    assert_eq!(fixture.started(), 1);
}

#[test]
fn a_server_runs_one_job_at_a_time() {
    let fixture = Fixture::new();
    let (first, second) = (id(NEW, 1), id(NEW, 2));
    fixture.start(&first).unwrap();
    let busy = JobAnswer::Busy { running: first };
    let answers = [fixture.start(&second).unwrap(), fixture.jobs().status(&second).unwrap()];
    keep("job-start.busy", &answers[0]);
    keep("job-status.unknown", &answers[1]);
    assert_eq!(answers, [busy, JobAnswer::Unknown]);
    fixture.server.state.set("inactive");
    assert_eq!(job(fixture.start(&second).unwrap()).state, JobState::Running);
}

#[test]
fn a_refused_job_starts_nothing_and_leaves_nothing() {
    let fixture = Fixture::new();
    let hour = Duration::from_secs(3600);
    assert!(fixture.start(&id(DAY + hour, 1)).is_err());
    let future = format!("{:012x}", (now() + DAY + hour).as_millis());
    let future = format!("{}-{}-7000-8000-000000000001", &future[..8], &future[8..]);
    assert!(fixture.start(&future).is_err());

    fixture.server.owned.set(false);
    assert!(fixture.start(&id(NEW, 1)).is_err());

    let error = fixture.jobs().start(br#"{"id":"planted-secret"}"#).unwrap_err();
    assert_eq!(format!("{error:?}").lines().next(), Some("Invalid job request"));
    assert_eq!((fixture.started(), fixture.kept()), (0, String::new()));
}

#[test]
fn a_unit_that_does_not_start_is_a_result() {
    let fixture = Fixture::new();
    fixture.server.starts.set(false);
    let status = job(fixture.start(&id(NEW, 1)).unwrap());
    assert_eq!(
        (status.state, status.problem),
        (JobState::Failed, Some(JobProblem::NotStarted))
    );
    assert!(status.finished_at.is_some());
}

#[test]
fn a_stop_is_told_apart_from_other_ends_and_keeps_an_earlier_result() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let first = id(NEW, 1);
    assert_eq!(jobs.stop(&first).unwrap(), JobAnswer::Unknown);
    fixture.start(&first).unwrap();
    let stopped = jobs.stop(&first).unwrap();
    keep("job-stop", &stopped);
    let stopped = job(stopped);
    assert_eq!((stopped.state, stopped.problem), (JobState::Stopped, None));
    assert_eq!(job(jobs.stop(&first).unwrap()), stopped);

    let second = id(NEW, 2);
    let mut status = job(fixture.start(&second).unwrap());
    jobs.end(&mut status, JobState::Succeeded, None).unwrap();
    assert_eq!(job(jobs.stop(&second).unwrap()).state, JobState::Succeeded);
}

#[test]
fn systemd_words_become_reasons_and_never_replace_a_result() {
    let (none, killed) = (
        "oom 3\noom_kill 0\noom_group_kill 0\n",
        "oom 1\noom_kill 1\noom_group_kill 0\n",
    );
    for (word, events, problem) in [
        ("timeout", none, JobProblem::TimeLimit),
        ("exit-code", killed, JobProblem::MemoryLimit),
        ("signal", killed, JobProblem::MemoryLimit),
        ("exit-code", none, JobProblem::Interrupted),
        ("success", "", JobProblem::Interrupted),
        ("${SERVICE_RESULT}", none, JobProblem::Interrupted),
    ] {
        let fixture = Fixture::new();
        fixture.server.memory_events.set(events);
        let jobs = fixture.jobs();
        let id = id(NEW, 1);
        fixture.start(&id).unwrap();
        assert!(jobs.finish(&id, word).is_err(), "outside its unit");
        fixture
            .server
            .cgroup
            .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
        jobs.finish(&id, word).unwrap();
        jobs.finish(&id, "success").unwrap();
        let status = job(jobs.status(&id).unwrap());
        assert_eq!((status.state, status.problem), (JobState::Failed, Some(problem)));
    }
}

#[test]
fn a_restore_that_was_cut_off_is_removed_before_it_has_a_result() {
    let fixture = Fixture::new();
    let id = id(NEW, 1);
    let request = JobRequest {
        id: id.clone(),
        work: JobWork::RestoreDatabase {
            allow_missing: false,
            database: database(),
            download: Download {
                url: "https://s3.example.com/a?planted".into(),
                bytes: 1,
                file_key: "0a".repeat(16),
            },
            keep_as: None,
        },
        limits: JobLimits::RESTORE,
    };
    let mut status = job(fixture.send(&request).unwrap());
    status.step = JobStep::RestoringData;
    fixture.jobs().write(&mut status).unwrap();
    // The server restarted, and PostgreSQL starts later than SSH.
    fixture.server.state.set("inactive");
    fixture.server.damaged.set(true);
    assert!(fixture.jobs().status(&id).is_err());
    fixture.server.damaged.set(false);
    let status = job(fixture.jobs().status(&id).unwrap());
    assert_eq!(
        (status.state, status.problem),
        (JobState::Failed, Some(JobProblem::Interrupted))
    );
    let calls = fixture.server.calls.borrow();
    let clean = calls.iter().filter(|call| call.contains("DROP ROLE IF EXISTS")).count();
    let name = format!("sokmo_restore_{}", id.replace('-', ""));
    assert!(clean == 1 && calls.iter().any(|call| call.contains(&name)));
}

fn switch(id: &str) -> Vec<u8> {
    let request = JobRequest {
        id: id.into(),
        work: JobWork::SwitchDatabase {
            allow_missing: false,
            database: database(),
            copy: "planted_name_restored_20261223_040506".into(),
            keep_as: "planted_name_before_20261223_040507".into(),
        },
        limits: JobLimits::DATABASE,
    };
    serde_json::to_vec(&request).unwrap()
}

/// See `jobs/restore/tests.rs` for the switch itself.
#[test]
fn a_switch_has_no_result_before_postgresql_says_whether_it_happened() {
    for (happened, state) in [(true, JobState::Succeeded), (false, JobState::Failed)] {
        let fixture = Fixture::new();
        let (jobs, id) = (fixture.jobs(), id(NEW, 1));
        jobs.start(&switch(&id)).unwrap();
        let cgroup = format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id));
        fixture.server.cgroup.replace(cgroup);
        fs::write(fixture.server.pipes.join(&id), switch(&id)).unwrap();

        fixture.server.damaged.set(true);
        assert!(jobs.finish(&id, "exit-code").is_err());
        fixture.server.state.set("inactive");
        let error = format!("{:#}", jobs.status(&id).unwrap_err());
        assert_eq!(error, "PostgreSQL has not said yet whether the switch happened");
        assert_eq!(jobs.read(&id).unwrap().unwrap().state, JobState::Running);

        fixture.server.damaged.set(false);
        fixture.server.owned.set(happened);
        assert_eq!(job(jobs.status(&id).unwrap()).state, state);
    }
}

/// PostgreSQL can be away for longer than old results are kept.
#[test]
fn a_result_that_comes_late_is_kept_for_the_panel() {
    let fixture = Fixture::new();
    let old = id(NEW, 1);
    fixture.jobs().start(&switch(&old)).unwrap();
    fixture.server.state.set("inactive");
    fixture.server.owned.set(true);
    // The same job, begun 8 days ago.
    let long_ago = id(DAY * 8, 2);
    let folder = fixture.dir.path().join("jobs");
    let status = fs::read_to_string(folder.join(format!("{old}.json"))).unwrap();
    fs::remove_file(folder.join(format!("{old}.json"))).unwrap();
    fs::write(folder.join(format!("{long_ago}.json")), status.replace(&old, &long_ago)).unwrap();

    fixture.start(&id(NEW, 3)).unwrap();
    assert_eq!(
        job(fixture.jobs().status(&long_ago).unwrap()).state,
        JobState::Succeeded
    );
}

/// Somebody copied a record by hand. Which job it tells of, nobody knows.
#[test]
fn a_record_under_the_name_of_another_job_stops_no_new_one() {
    let fixture = Fixture::new();
    let old = id(NEW, 1);
    fixture.jobs().start(&switch(&old)).unwrap();
    fixture.server.state.set("inactive");
    fixture.server.owned.set(true);
    let folder = fixture.dir.path().join("jobs");
    let copies = [id(DAY * 8, 2), id(NEW, 3)].map(|id| folder.join(format!("{id}.json")));
    for copy in &copies {
        fs::copy(folder.join(format!("{old}.json")), copy).unwrap();
    }

    fixture.start(&id(NEW, 4)).unwrap();
    assert_eq!(copies.map(|copy| copy.exists()), [false, true]);
}

/// Other jobs of the server do not wait for PostgreSQL then.
#[test]
fn a_switch_that_never_began_is_a_failure_at_once() {
    let fixture = Fixture::new();
    let (jobs, id) = (fixture.jobs(), id(NEW, 1));
    jobs.start(&switch(&id)).unwrap();
    let cgroup = format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id));
    fixture.server.cgroup.replace(cgroup);
    fs::write(fixture.server.pipes.join(&id), switch(&id)).unwrap();
    // No cluster is online, and nothing else answers either.
    fixture.server.damaged.set(true);
    jobs.run(&id).unwrap();
    let status = jobs.read(&id).unwrap().unwrap();
    assert_eq!(
        (status.state, status.problem),
        (JobState::Failed, Some(JobProblem::SwitchFailed))
    );
}

#[test]
fn a_switch_that_happened_is_a_success_although_its_job_was_cut_off() {
    for (happened, state) in [(true, JobState::Succeeded), (false, JobState::Failed)] {
        let fixture = Fixture::new();
        let id = id(NEW, 1);
        fixture.jobs().start(&switch(&id)).unwrap();
        fixture.server.state.set("inactive");
        fixture.server.owned.set(happened);
        assert_eq!(job(fixture.jobs().status(&id).unwrap()).state, state);
    }
}

#[test]
fn the_unit_has_every_limit_and_none_of_the_request() {
    let id = id(NEW, 1);
    let args = unit_args(&request(&id), Path::new(DIR));
    for limit in [
        "RuntimeMaxSec=21600",
        "MemoryMax=512M",
        "MemorySwapMax=0",
        "LimitFSIZE=1M",
        "LimitCORE=0",
        "TasksMax=32",
        "ProtectSystem=strict",
        "ReadWritePaths=/var/lib/sokmo/jobs",
        "StandardOutput=null",
        "StandardError=null",
    ] {
        assert!(args.contains(&format!("--property={limit}")), "{limit}");
    }
    assert!(args.contains(&format!(
        "--property=ExecStopPost=/usr/sbin/sokmo-agent job finish {id} ${{SERVICE_RESULT}}"
    )));
    assert!(args.ends_with(&["/usr/sbin/sokmo-agent", "job", "run", &id].map(String::from)));
    assert!(!args.join(" ").contains("planted"));
}

#[test]
fn a_build_has_its_own_lane_and_its_unit_may_write_only_there() {
    let id = id(NEW, 1);
    let build = JobRequest {
        id: id.clone(),
        work: JobWork::Build(sokmo_engine::build::BuildWork {
            site: 1,
            owner: "planted-owner".into(),
            code: "https://codeload.example.com/a?token=planted".into(),
            sign_in: Some(r#"{"http-basic":{"a.example":{"username":"a","password":"planted"}}}"#.into()),
            install: Some("planted".into()),
            used_mib: None,
            frontend: None,
            fresh: false,
        }),
        limits: JobLimits::BUILD,
    };
    let args = unit_args(&build, Path::new(build::DIR));
    for limit in [
        "RuntimeMaxSec=900",
        "MemoryMax=256M",
        "TimeoutStopSec=60",
        "ProtectSystem=strict",
        "ReadWritePaths=/var/lib/sokmo/builds",
        "ProtectHome=yes",
        "StandardOutput=null",
    ] {
        assert!(args.contains(&format!("--property={limit}")), "{limit}");
    }
    assert!(args.contains(&format!(
        "--property=ExecStopPost=/usr/sbin/sokmo-agent build finish {id} ${{SERVICE_RESULT}}"
    )));
    assert!(args.ends_with(&["/usr/sbin/sokmo-agent", "build", "run", &id].map(String::from)));
    assert!(!args.join(" ").contains("planted"));

    let fixture = Fixture::new();
    let refused = |jobs: Jobs<'_, _>, request: &JobRequest| {
        let error = jobs.start(&serde_json::to_vec(request).unwrap()).unwrap_err();
        assert_eq!(error.to_string(), "Another command starts this");
    };
    refused(fixture.jobs(), &build);
    let builds = Jobs {
        lane: Lane::Builds,
        ..fixture.jobs()
    };
    refused(builds, &request(&id));
    assert_eq!(fixture.started(), 0);
}

fn php_request(id: &str) -> JobRequest {
    JobRequest {
        id: id.into(),
        work: JobWork::InstallPhp {
            version: PhpVersion::V8_4,
        },
        limits: JobLimits::PACKAGES,
    }
}

#[test]
fn a_reason_is_kept_and_a_stop_is_left_to_systemd() {
    assert_eq!(problem(Ok(())).unwrap(), None);
    let busy = problem(Err(JobProblem::PackagesBusy.into())).unwrap();
    assert_eq!(busy, Some(JobProblem::PackagesBusy));
    let hidden = anyhow::anyhow!("planted").context(JobProblem::WrongKey);
    assert_eq!(problem(Err(hidden)).unwrap(), Some(JobProblem::WrongKey));
    assert!(problem(Err(anyhow::anyhow!("Stopped"))).is_err());
}

#[test]
fn a_job_never_keeps_or_answers_a_url_a_key_or_data() {
    let fixture = Fixture::new();
    let id = id(NEW, 1);
    let mut said = serde_json::to_string(&fixture.start(&id).unwrap()).unwrap();
    fixture.server.received.take().unwrap().recv().unwrap();
    let jobs = fixture.jobs();
    let mut status = jobs.read(&id).unwrap().unwrap();

    let mut noisy = Command::new("/bin/sh");
    noisy.args([
        "-c",
        "echo planted-row; echo 'https://planted.example/x?X-Amz-Signature=planted AGE-SECRET-KEY-planted' >&2; exit 1",
    ]);
    let problem = dump(noisy, &mut io::sink(), |bytes| {
        status.bytes = bytes;
        jobs.write(&mut status)
    })
    .unwrap();
    assert_eq!(problem, Some(JobProblem::DumpFailed));
    said += &fixture.kept();
    jobs.end(&mut status, JobState::Failed, problem).unwrap();
    said += &fixture.kept();
    for answer in [jobs.status(&id), jobs.stop(&id), fixture.start(&id)] {
        said += &serde_json::to_string(&answer.unwrap()).unwrap();
    }
    said += &fixture
        .server
        .calls
        .borrow()
        .iter()
        .filter(|c| c.contains("systemd-run"))
        .cloned()
        .collect::<String>();
    assert!(said.contains("\"bytes\":12"), "{said}");
    assert!(!said.contains("planted") && !said.contains("http"), "{said}");

    check_status_fields(status);
}

fn check_status_fields(status: JobStatus) {
    // A new field must be a number or a fixed word too, or be added here with a reason.
    let JobStatus {
        id: _, // checked: a UUID in one spelling
        kind:
            JobKind::MeasureDump
            | JobKind::BackUp
            | JobKind::InstallPhp
            | JobKind::InstallDatabase
            | JobKind::RemovePhp
            | JobKind::ChangePhp
            | JobKind::RestoreDatabase
            | JobKind::SwitchDatabase
            | JobKind::RemoveCopy
            | JobKind::Build
            | JobKind::SetComposer
            | JobKind::SetRedis
            | JobKind::RemoveRedis
            | JobKind::SendRelease
            | JobKind::TakeRelease
            | JobKind::Unknown,
        state: JobState::Running | JobState::Succeeded | JobState::Failed | JobState::Stopped | JobState::Unknown,
        step:
            JobStep::Starting
            | JobStep::Dumping
            | JobStep::Installing
            | JobStep::Removing
            | JobStep::Checking
            | JobStep::Trying
            | JobStep::Changing
            | JobStep::RestartingWorkers
            | JobStep::Restoring
            | JobStep::ReadingBackup
            | JobStep::RestoringData
            | JobStep::BuildingIndexes
            | JobStep::CountingRows
            | JobStep::SwitchingDatabase
            | JobStep::RemovingDatabase
            | JobStep::GettingCode
            | JobStep::InstallingPackages
            | JobStep::PreparingApp
            | JobStep::InstallingFrontend
            | JobStep::BuildingFrontend
            | JobStep::PackingRelease
            | JobStep::GettingComposer
            | JobStep::SendingRelease
            | JobStep::TakingRelease
            | JobStep::Unknown,
        started_at: 0..=u64::MAX,
        updated_at: 0..=u64::MAX,
        finished_at: None | Some(0..=u64::MAX),
        bytes: 0..=u64::MAX,
        postgres: None | Some(0..=u16::MAX),
        database: DatabaseKind::Postgresql | DatabaseKind::Mysql | DatabaseKind::Mariadb,
        release: _, // `script::version` lets only two or three numbers with dots between them pass
        // Names of tables, at most 20 in plain letters. "Some tables were not copied at one moment" tells
        // nobody which ones to look at.
        unsteady: _,
        problem: _, // `JobProblem` is `Copy`, so it cannot hold text
        // Names from the app itself. `laravel_php::missing` lets only a few short, plain words pass,
        // because "an extension is missing" helps nobody without its name.
        missing: _,
        health: None | Some(0..=u16::MAX),
        old_php: _,  // `OldPhp` is `Copy`: four numbers
        restored: _, // `Copy` too
        space: _,
        // One name in the folder of MySQL, or the place of one file or link in a release, as a plain line. Without it
        // nobody knows what to move away.
        in_the_way: _,
        // Only a PHP job fills it, with lines of apt that `php::said` knows by their shape, at most 100
        // short ones. Without them a person looks at one sentence for a minute.
        output: _,
        // Numbers, a SHA-256 of the agent, and three versions. The one of PHP comes from the build, which says
        // it as the first line of a file in the release anyway.
        build: _,
        composer: _, // `is_composer_version` lets only three numbers pass
        redis: _,    // a version of digits and dots, a number, and a path with the name of the site
        redis_jobs: None | Some(0..=u64::MAX),
        release_copy: _, // the name of a folder, a SHA-256 and three numbers
    } = status;
}

#[test]
fn a_job_for_mysql_asks_for_the_mark_and_cleans_up_there() {
    let fixture = Fixture::new();
    let start = |last: u8, restore: bool| {
        let mut request = request(&id(NEW, last));
        let database = DatabaseIdentity {
            kind: DatabaseKind::Mysql,
            ..database()
        };
        request.work = if restore {
            JobWork::RestoreDatabase {
                allow_missing: false,
                database,
                download: sokmo_engine::restore::Download {
                    url: "https://s3.example.com/a?b".into(),
                    bytes: 1,
                    file_key: "0a".repeat(16),
                },
                keep_as: None,
            }
        } else {
            JobWork::MeasureDump { database }
        };
        fixture.jobs().start(&serde_json::to_vec(&request).unwrap())
    };
    fixture.server.owned.set(false);
    assert!(
        start(1, true)
            .unwrap_err()
            .to_string()
            .contains("no such site database")
    );
    assert_eq!(fixture.started(), 0);
    fixture.server.owned.set(true);
    let mut status = job(start(1, true).unwrap());
    assert_eq!(
        (status.state, status.database),
        (JobState::Running, DatabaseKind::Mysql)
    );

    status.step = JobStep::RestoringData;
    fixture.jobs().write(&mut status).unwrap();
    // The server restarted, and MySQL is slower than the panel.
    fixture.server.state.set("inactive");
    fixture.server.damaged.set(true);
    assert!(fixture.jobs().status(&status.id).is_err());
    fixture.server.damaged.set(false);
    fixture.server.calls.borrow_mut().clear();
    let ended = job(fixture.jobs().status(&status.id).unwrap());
    assert_eq!(ended.problem, Some(JobProblem::Interrupted));
    let calls = fixture.server.calls.borrow().join("\n");
    assert!(calls.contains("DROP DATABASE IF EXISTS `sokmo_restore_019b4d3c7a007c3e9b1a0123456789ab`"));
    assert!(!calls.contains("runuser"), "{calls}");
    // Also when it was complete, but without a result.
    let own = format!("user = '{}' AND", status.id.replace('-', ""));
    assert!(calls.contains(&own), "{calls}");

    // A dump only had an account that reads. Its result does not wait for MySQL.
    let status = job(start(2, false).unwrap());
    fixture.server.state.set("inactive");
    fixture.server.damaged.set(true);
    let ended = job(fixture.jobs().status(&status.id).unwrap());
    assert_eq!(ended.problem, Some(JobProblem::Interrupted));
}

#[test]
fn a_job_is_cleared_only_when_it_is_over_and_for_the_owner_of_the_site() {
    let fixture = Fixture::new();
    let job = id(Duration::ZERO, 1);
    let clear = |kind| {
        let mut database = database();
        database.kind = kind;
        let request = ClearJob {
            id: job.clone(),
            database,
        };
        fixture.jobs().clear(&serde_json::to_vec(&request).unwrap())
    };
    let sent = |what: &str| fixture.server.calls.borrow().iter().any(|call| call.contains(what));
    for kind in [DatabaseKind::Postgresql, DatabaseKind::Mysql] {
        fixture.server.state.set("activating");
        assert_eq!(clear(kind).unwrap().state, Cleared::Working);
        fixture.server.owned.set(false);
        assert_eq!(clear(kind).unwrap_err().to_string(), NO_SUCH_DATABASE);
        fixture.server.owned.set(true);
    }
    // In MySQL nothing says for whom a job worked, so nothing of it is touched.
    fixture.server.state.set("inactive");
    assert_eq!(clear(DatabaseKind::Mysql).unwrap().state, Cleared::Unproven);
    assert!(!sent("DROP") && !sent("KILL") && !sent("pg_terminate_backend"));
    assert!(fixture.jobs().clear(b"{\"id\":\"x\"}").is_err());
}

impl Fixture {
    fn interrupted(&self, kind: DatabaseKind, last: u8) -> String {
        let id = id(NEW, last);
        let mut status = restore::tests::status(&id);
        status.step = JobStep::RestoringData;
        status.database = kind;
        self.jobs().write(&mut status).unwrap();
        self.down(kind).set(true);
        id
    }

    fn down(&self, kind: DatabaseKind) -> &Cell<bool> {
        match kind {
            DatabaseKind::Postgresql => &self.server.postgres_down,
            _ => &self.server.mysql_down,
        }
    }

    fn send(&self, request: &JobRequest) -> Result<JobAnswer> {
        self.jobs().start(&serde_json::to_vec(request).unwrap())
    }

    fn runs(&self, request: JobRequest) {
        assert_eq!(job(self.send(&request).unwrap()).state, JobState::Running);
        self.server.state.set("inactive");
    }

    fn pending(&self, id: &str) {
        let status = self.jobs().read(id).unwrap().unwrap();
        assert_eq!(
            (status.state, status.finished_at, status.problem),
            (JobState::Running, None, None)
        );
    }

    fn refused(&self, request: JobRequest, program: DatabaseKind) -> JobAnswer {
        let before = self.started();
        let answer = self.send(&request).unwrap();
        let status = job(answer.clone());
        assert_eq!(status.state, JobState::Failed);
        let message = status.problem.unwrap().message_for(status.database);
        assert!(
            message.contains(program.name()) && message.contains("try again"),
            "{message}"
        );
        assert_eq!(self.started(), before);
        assert_eq!(self.jobs().status(&request.id).unwrap(), answer);
        answer
    }
}

fn backup(kind: DatabaseKind, last: u8) -> JobRequest {
    JobRequest {
        work: JobWork::BackUp {
            database: DatabaseIdentity { kind, ..database() },
            upload: Upload {
                recipient: dumps::new_key().to_public().to_string(),
                url: "https://s3.example.com/a?planted".into(),
                part_mib: 5,
                signatures: vec!["a".repeat(64)],
            },
        },
        ..request(&id(NEW, last))
    }
}

fn other_jobs(down: DatabaseKind, up: DatabaseKind) {
    let fixture = Fixture::new();
    let old = fixture.interrupted(down, 1);
    fixture.runs(php_request(&id(NEW, 2)));
    fixture.runs(backup(up, 3));
    let answer = fixture.refused(backup(down, 4), down);
    if down == DatabaseKind::Mysql {
        keep("job-start.cleanup", &answer);
    }
    fixture.pending(&old);
    fixture.down(down).set(false);
    let ended = job(fixture.jobs().status(&old).unwrap());
    assert_eq!(
        (ended.state, ended.problem),
        (JobState::Failed, Some(JobProblem::Interrupted))
    );
}

#[test]
fn pending_mysql_cleanup_allows_php_and_a_postgresql_backup() {
    other_jobs(DatabaseKind::Mysql, DatabaseKind::Postgresql);
}

#[test]
fn pending_postgresql_cleanup_allows_php_and_a_mysql_backup() {
    other_jobs(DatabaseKind::Postgresql, DatabaseKind::Mysql);
}

#[test]
fn pending_cleanup_allows_repair_of_the_installed_program() {
    for program in [DatabaseKind::Mysql, DatabaseKind::Mariadb] {
        let fixture = Fixture::new();
        let old = fixture.interrupted(program, 1);
        fixture.runs(JobRequest {
            work: JobWork::InstallDatabase {
                program,
                version: program.suggested().into(),
            },
            ..php_request(&id(NEW, 2))
        });
        fixture.pending(&old);
        fixture.refused(backup(program, 3), program);
    }
}

#[test]
fn pending_cleanup_keeps_the_job_and_stop_request_past_seven_days() {
    let fixture = Fixture::new();
    let old = fixture.interrupted(DatabaseKind::Mysql, 1);
    fs::write(fixture.jobs().stopping(&old), "").unwrap();
    CLOCK.set(Some(now() + KEEP + DAY));
    fixture.runs(php_request(&id(NEW, 2)));
    fixture.pending(&old);
    fixture.server.mysql_down.set(false);
    fixture.runs(backup(DatabaseKind::Mysql, 3));
    let ended = job(fixture.jobs().status(&old).unwrap());
    assert_eq!(
        (ended.state, ended.finished_at),
        (JobState::Stopped, Some(now().as_secs()))
    );
}

#[test]
fn pending_cleanup_needs_a_definite_answer_from_systemd() {
    let fixture = Fixture::new();
    let old = fixture.interrupted(DatabaseKind::Mysql, 1);
    let php = php_request(&id(NEW, 2));
    for state in ["unavailable", "timeout", "deactivating"] {
        fixture.server.state.set(state);
        assert!(matches!(fixture.send(&php), Err(_) | Ok(JobAnswer::Busy { .. })));
        assert_eq!(fixture.started(), 0);
        fixture.pending(&old);
    }
    fixture.server.state.set("failed");
    fixture.runs(php);
}

#[test]
fn pending_cleanup_is_retried_before_refusing_the_next_backup() {
    let fixture = Fixture::new();
    let old = fixture.interrupted(DatabaseKind::Mysql, 1);
    fixture.refused(backup(DatabaseKind::Mysql, 2), DatabaseKind::Mysql);
    fixture.server.mysql_down.set(false);
    fixture.runs(backup(DatabaseKind::Mysql, 3));
    let status = fixture.jobs().read(&old).unwrap().unwrap();
    assert_eq!(status.problem, Some(JobProblem::Interrupted));
}

#[test]
fn pending_cleanups_of_both_programs_are_independent() {
    let fixture = Fixture::new();
    let mysql = fixture.interrupted(DatabaseKind::Mysql, 1);
    let postgres = fixture.interrupted(DatabaseKind::Postgresql, 2);
    fixture.runs(php_request(&id(NEW, 3)));
    fixture.refused(backup(DatabaseKind::Mysql, 4), DatabaseKind::Mysql);
    fixture.refused(backup(DatabaseKind::Postgresql, 5), DatabaseKind::Postgresql);
    fixture.server.postgres_down.set(false);
    fixture.runs(backup(DatabaseKind::Postgresql, 6));
    fixture.pending(&mysql);
    assert_eq!(
        fixture.jobs().read(&postgres).unwrap().unwrap().problem,
        Some(JobProblem::Interrupted)
    );
}

#[test]
fn pending_switch_waits_for_its_mark_and_blocks_postgresql_work() {
    let fixture = Fixture::new();
    let old = id(NEW, 1);
    fixture.jobs().start(&switch(&old)).unwrap();
    fixture.server.state.set("inactive");
    fixture.server.postgres_down.set(true);
    fixture.runs(backup(DatabaseKind::Mysql, 2));
    let postgres = DatabaseKind::Postgresql;
    let refused = fixture.refused(backup(postgres, 3), postgres);
    keep("job-start.switch-pending", &refused);
    fixture.refused(serde_json::from_slice(&switch(&id(NEW, 4))).unwrap(), postgres);
    fixture.refused(
        JobRequest {
            work: JobWork::RestoreDatabase {
                allow_missing: false,
                database: database(),
                download: Download {
                    url: "https://s3.example.com/a?b".into(),
                    bytes: 1,
                    file_key: "0a".repeat(16),
                },
                keep_as: None,
            },
            ..request(&id(NEW, 5))
        },
        postgres,
    );
    fixture.pending(&old);
    fixture.server.postgres_down.set(false);
    fixture.runs(backup(postgres, 6));
    assert_eq!(fixture.jobs().read(&old).unwrap().unwrap().state, JobState::Succeeded);
}

#[test]
fn pending_postgresql_cleanup_blocks_an_installation_that_would_reconfigure_it() {
    let fixture = Fixture::new();
    let old = fixture.interrupted(DatabaseKind::Postgresql, 1);
    let install = JobRequest {
        work: JobWork::InstallDatabase {
            program: DatabaseKind::Mysql,
            version: "9.7".into(),
        },
        ..php_request(&id(NEW, 2))
    };
    fixture.refused(install, DatabaseKind::Postgresql);
    fixture.pending(&old);
}

#[test]
fn curl_inherits_the_settings_pipe_and_reads_to_the_end() -> Result<()> {
    let settings = "url = \"https://example.com/object\"\ncontinue-at = 12\n";
    let pipe = upload::curl_pipe(settings)?;
    let output = Command::new("/bin/cat")
        .arg(format!("/dev/fd/{}", pipe.as_raw_fd()))
        .output()?;
    assert!(output.status.success());
    assert_eq!(output.stdout, settings.as_bytes());
    Ok(())
}
