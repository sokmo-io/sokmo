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

mod sweep;

/// Stands in for systemd and PostgreSQL. `systemd-run` reads the pipe as the unit would.
struct Server {
    calls: RefCell<Vec<String>>,
    state: Cell<&'static str>,
    owned: Cell<bool>,
    starts: Cell<bool>,
    cgroup: RefCell<String>,
    memory_events: Cell<&'static str>,
    pipes: PathBuf,
    received: RefCell<Option<Receiver<Vec<u8>>>>,
    /// Reading the sites fails, and with it putting one back.
    damaged: Cell<bool>,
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
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        Ok(match (program, args[0]) {
            ("/usr/bin/pg_lsclusters", "--no-header") => String::new(),
            (SYSTEMCTL, "show") if self.state.get() == "unavailable" => bail!("No answer from systemd"),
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
            ("/usr/sbin/runuser", _) if input.starts_with(b"SELECT pg_terminate_backend") => {
                ensure!(!self.damaged.get(), "PostgreSQL is not up yet");
                let sql = String::from_utf8_lossy(input).into_owned();
                self.calls.borrow_mut().push(sql);
                // Nothing works on it any more.
                "0\n".into()
            }
            ("/usr/bin/timeout", _) if args[2] == "/usr/bin/mysql" => {
                let sql = String::from_utf8_lossy(input).into_owned();
                ensure!(!self.damaged.get(), "MySQL is not up yet");
                let answer = if sql.starts_with("SELECT 'database'") {
                    let owner = if self.owned.get() { "planted-owner" } else { "another" };
                    format!("database\t\t\naccount\tlocalhost\tsokmo:{owner}\n")
                } else if sql.starts_with("SELECT 'account'") {
                    "copy\tsokmo_restore_019b4d3c7a007c3e9b1a0123456789ab\n".into()
                } else {
                    String::new()
                };
                self.calls.borrow_mut().push(sql);
                answer
            }
            ("/usr/sbin/runuser", _) => {
                ensure!(!self.damaged.get(), "PostgreSQL is not up yet");
                assert!(input.starts_with(b"SELECT count(*)"));
                format!("{}\n", u8::from(self.owned.get()))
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
        let dir = tempfile::tempdir().unwrap();
        let pipes = dir.path().join("pipes");
        fs::create_dir(&pipes).unwrap();
        fs::create_dir(dir.path().join("jobs")).unwrap();
        let server = Server {
            calls: RefCell::default(),
            state: Cell::new("inactive"),
            owned: Cell::new(true),
            starts: Cell::new(true),
            cgroup: RefCell::default(),
            memory_events: Cell::new("oom 0\noom_kill 0\noom_group_kill 0\n"),
            pipes,
            received: RefCell::default(),
            damaged: Cell::new(false),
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
    fixture.jobs().start(&serde_json::to_vec(&request).unwrap()).unwrap();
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
fn a_job_with_packages_may_write_everywhere_and_dpkg_is_not_killed() {
    let args = unit_args(&php_request(&id(NEW, 1)), Path::new(DIR));
    for limit in [
        "RuntimeMaxSec=1800",
        "MemoryMax=1024M",
        "LimitFSIZE=1024M",
        "TasksMax=512",
        "KillMode=mixed",
        "TimeoutStopSec=600",
        "StandardError=null",
    ] {
        assert!(args.contains(&format!("--property={limit}")), "{limit}");
    }
    assert!(
        !args
            .iter()
            .any(|arg| arg.contains("Protect") || arg.contains("ReadWrite"))
    );
    const { assert!(APT_WAIT.as_secs() * 2 < JobLimits::PACKAGES.seconds as u64) };
}

#[test]
fn a_php_job_that_was_cut_off_repairs_apt_before_it_reports() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let status = job(jobs.start(&serde_json::to_vec(&php_request(&id)).unwrap()).unwrap());
    assert_eq!((status.kind, status.state), (JobKind::InstallPhp, JobState::Running));
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
    let repairs = || {
        let calls = fixture.server.calls.borrow();
        calls.iter().filter(|call| call.contains("--configure -a")).count()
    };
    fixture.server.memory_events.set("oom 1\noom_kill 1\n");
    jobs.finish(&id, "oom-kill").unwrap();
    assert_eq!(repairs(), 1);
    let status = job(jobs.status(&id).unwrap());
    assert_eq!(status.problem, Some(JobProblem::MemoryLimit));
    jobs.finish(&id, "success").unwrap();
    assert_eq!(repairs(), 1);
}

fn change_request(id: &str) -> JobRequest {
    JobRequest {
        work: JobWork::ChangePhp {
            settings: None,
            extensions: None,
            site: 7,
            owner: "owner-7".into(),
            version: PhpVersion::V8_5,
            health_path: "/up".into(),
        },
        ..php_request(id)
    }
}

#[test]
fn a_change_of_an_unknown_site_starts_nothing_and_says_so() {
    let fixture = Fixture::new();
    let request = serde_json::to_vec(&change_request(&id(NEW, 1))).unwrap();
    let error = fixture.jobs().start(&request).unwrap_err();
    assert_eq!(error.to_string(), "This server has no such site");
    assert_eq!((fixture.started(), fixture.kept()), (0, String::new()));
}

#[test]
fn a_change_that_was_cut_off_puts_the_site_back_before_it_reports() {
    for (damaged, stop, step, state, problem) in [
        (
            false,
            false,
            JobStep::Changing,
            JobState::Failed,
            Some(JobProblem::TimeLimit),
        ),
        (false, true, JobStep::Changing, JobState::Stopped, None),
        // Also a requested stop must not hide a site that is still broken.
        (
            true,
            true,
            JobStep::Changing,
            JobState::Failed,
            Some(JobProblem::PhpNotRestored),
        ),
        (
            false,
            false,
            JobStep::Installing,
            JobState::Failed,
            Some(JobProblem::TimeLimit),
        ),
    ] {
        let fixture = Fixture::new();
        let jobs = fixture.jobs();
        let id = id(NEW, 1);
        let mut status = job(fixture.start(&id).unwrap());
        status.kind = JobKind::ChangePhp;
        status.step = step;
        jobs.write(&mut status).unwrap();
        if stop {
            fs::write(jobs.stopping(&id), "").unwrap();
        }
        fixture
            .server
            .cgroup
            .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
        fixture.server.damaged.set(damaged);
        jobs.finish(&id, "timeout").unwrap();
        let status = job(jobs.status(&id).unwrap());
        assert_eq!((status.state, status.problem), (state, problem));
        // apt was at work only in the first step.
        let calls = fixture.server.calls.borrow();
        let repaired = calls.iter().any(|call| call.contains("--configure -a"));
        assert_eq!(repaired, step == JobStep::Installing);
    }
}

#[test]
fn a_record_that_cannot_be_read_does_not_make_a_cut_off_change_of_another_site_look_broken() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    status.kind = JobKind::ChangePhp;
    status.step = JobStep::Installing;
    jobs.write(&mut status).unwrap();
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
    fixture.server.neighbour.set(true);
    jobs.finish(&id, "timeout").unwrap();
    let status = job(jobs.status(&id).unwrap());
    assert_eq!(status.problem, Some(JobProblem::TimeLimit));
    // The repair of apt was left out too, as long as this counted as a site that stays broken.
    let calls = fixture.server.calls.borrow();
    assert!(calls.iter().any(|call| call.contains("--configure -a")));
}

#[test]
fn a_server_that_shuts_down_is_not_a_site_that_stays_broken() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    status.kind = JobKind::ChangePhp;
    status.step = JobStep::Changing;
    jobs.write(&mut status).unwrap();
    fixture
        .server
        .cgroup
        .replace(format!("0::/system.slice/{}\n", Lane::Jobs.unit(&id)));
    fixture.server.shuts_down.set(true);
    // Nothing starts any more, so every check of the change fails too.
    for problem in [JobProblem::TrialFailed, JobProblem::PhpNotRestored] {
        assert_eq!(
            jobs.cause(&status, Some(problem)).unwrap(),
            Some(JobProblem::Interrupted)
        );
    }
    assert_eq!(jobs.cause(&status, None).unwrap(), None);
    fixture.server.damaged.set(true);
    jobs.finish(&id, "signal").unwrap();
    let status = job(jobs.status(&id).unwrap());
    assert_eq!(
        (status.state, status.problem),
        (JobState::Failed, Some(JobProblem::Interrupted))
    );
}

#[test]
fn what_a_change_reports_is_kept_for_the_panel() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    let old = OldPhp {
        scheduler: 1,
        ..OldPhp::default()
    };
    for told in [
        Told::Step(JobStep::Trying),
        Told::Missing(vec!["gmp".into()]),
        Told::Health(Some(500)),
        Told::OldPhp(old),
    ] {
        jobs.tell(&mut status, told).unwrap();
    }
    let kept = jobs.read(&id).unwrap().unwrap();
    assert_eq!(
        (kept.step, kept.health, kept.old_php),
        (JobStep::Trying, Some(500), Some(old))
    );
    assert_eq!(kept.missing, ["gmp"]);
    jobs.end(&mut status, JobState::Failed, Some(JobProblem::SiteUnhealthy))
        .unwrap();
    keep("job-status.failed", &jobs.status(&id).unwrap());
}

#[test]
fn a_program_that_the_kernel_ended_for_memory_is_not_blamed() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let status = job(jobs
        .start(&serde_json::to_vec(&php_request(&id(NEW, 1))).unwrap())
        .unwrap());
    let failed = Some(JobProblem::PackagesFailed);
    assert_eq!(jobs.cause(&status, failed).unwrap(), failed);
    fixture.server.calls.borrow_mut().clear();
    fixture.server.memory_events.set("oom 1\noom_kill 1\n");
    assert_eq!(jobs.cause(&status, None).unwrap(), None);
    assert!(fixture.server.calls.borrow().is_empty());
    assert_eq!(jobs.cause(&status, failed).unwrap(), Some(JobProblem::MemoryLimit));
    assert!(
        fixture
            .server
            .calls
            .borrow()
            .iter()
            .any(|call| call.contains("--configure -a"))
    );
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
        // One name in the folder of MySQL, as a plain line. Without it nobody knows what to move away.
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
    } = status;
}

#[test]
fn what_apt_says_is_in_the_status_while_it_works() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let mut status = job(fixture.start(&id(NEW, 1)).unwrap());
    fixture
        .server
        .apt
        .set("echo 'Setting up first (1) ...'; sleep 3; echo 'Setting up second (1) ...'");
    let path = jobs.path(&status.id);
    let watcher = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2200));
        serde_json::from_slice::<JobStatus>(&fs::read(path).unwrap()).unwrap()
    });
    let problem = jobs.packages(&mut status, |php| php.repair()).unwrap();
    assert_eq!(watcher.join().unwrap().output.lines, ["Setting up first (1) ..."]);
    jobs.end(&mut status, JobState::Succeeded, problem).unwrap();
    keep("job-status", &jobs.status(&status.id).unwrap());
    // The last line comes with the result, however soon after it that is.
    let kept = jobs.read(&status.id).unwrap().unwrap();
    assert_eq!(kept.output.lines.len(), 2);
}

#[test]
fn a_flood_from_a_package_leaves_a_small_status_without_its_secrets() {
    let fixture = Fixture::new();
    let jobs = fixture.jobs();
    let mut status = job(fixture.start(&id(NEW, 1)).unwrap());
    fixture.server.apt.set(
        r#"printf '\033]0;planted\007\033[31mE: \033[2J"\\https://acme:planted@apt.example.com/planted\033[0m\n'
        echo 'Your new password is planted'
        echo 'Setting up the password planted ...' >&2
        head -c 2000000 /dev/zero | tr '\0' '"'; echo
        i=0; while [ $i -lt 5000 ]; do i=$((i+1)); echo "Setting up a$i (1) ..."; done
        printf 'E: '; head -c 2000000 /dev/zero | tr '\0' '"'"#,
    );
    jobs.packages(&mut status, |php| php.repair()).unwrap();
    jobs.end(&mut status, JobState::Succeeded, None).unwrap();
    let kept = fixture.kept();
    assert!(!kept.contains("planted") && !kept.contains("u001b"), "{kept}");
    assert!(kept.len() < 32 * 1024, "{}", kept.len());
    let output = jobs.read(&status.id).unwrap().unwrap().output;
    assert_eq!(output.lines.len(), MAX_OUTPUT_LINES);
    assert_eq!(output.before as usize + output.lines.len(), 5002);
}

#[test]
fn a_status_that_cannot_be_written_does_not_stop_apt() {
    let fixture = Fixture::new();
    let mut status = job(fixture.start(&id(NEW, 1)).unwrap());
    let nowhere = Jobs {
        dir: fixture.dir.path().join("gone"),
        ..fixture.jobs()
    };
    fixture
        .server
        .apt
        .set("echo 'Setting up a (1) ...'; sleep 1.5; echo 'Setting up b (1) ...'");
    assert_eq!(nowhere.packages(&mut status, |php| php.repair()).unwrap(), None);
    assert_eq!(status.output.lines.len(), 2);
}

fn shell(script: &str) -> Result<(u64, Option<JobProblem>)> {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let mut total = 0;
    let problem = dump(command, &mut io::sink(), |bytes| {
        total = bytes;
        Ok(())
    })?;
    Ok((total, problem))
}

#[test]
fn a_dump_is_counted_and_its_end_is_judged() {
    let count = |script| shell(script).unwrap();
    assert_eq!(count("head -c 3000000 /dev/zero"), (3_000_000, None));
    // More than a pipe holds on both sides at once.
    let both = "head -c 300000 /dev/zero >&2; head -c 300000 /dev/zero; head -c 300000 /dev/zero >&2";
    assert_eq!(count(both), (300_000, None));
    assert_eq!(count("exit 0"), (0, Some(JobProblem::DumpFailed)));
    assert_eq!(count("echo x; exit 1"), (2, Some(JobProblem::DumpFailed)));
    let locked = "echo 'pg_dump: detail: Query was: LOCK TABLE public.t IN ACCESS SHARE MODE' >&2; exit 1";
    assert_eq!(count(locked), (0, Some(JobProblem::TableLocked)));
    // Stopped from outside: systemd knows why, so the runner must not decide.
    for stopped in [
        "kill -9 $$",
        "exit 143",
        "echo 'pg_dump: terminated by user' >&2; exit 1",
    ] {
        assert!(shell(stopped).is_err(), "{stopped}");
    }
}

#[expect(deprecated)]
fn new_key() -> age::x25519::Identity {
    age::x25519::Identity::generate()
}

fn back_up(
    storage: &Storage,
    key: &age::x25519::Identity,
    script: &str,
) -> (JobStatus, Result<Option<JobProblem>>, String) {
    back_up_with(DatabaseKind::Postgresql, storage, key, script)
}

fn back_up_with(
    program: DatabaseKind,
    storage: &Storage,
    key: &age::x25519::Identity,
    script: &str,
) -> (JobStatus, Result<Option<JobProblem>>, String) {
    let fixture = Fixture::new();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    status.database = program;
    let recipient = key.to_public().to_string();
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let result = fixture
        .jobs()
        .back_up(&mut status, command, &storage.upload(&recipient, 3));
    (status, result, fixture.kept())
}

#[test]
fn storage_gets_the_dump_encrypted_and_only_the_key_opens_it() {
    let key = new_key();
    let storage = Storage::new([]);
    // Longer than one part, and with text that is easy to find when it is not encrypted.
    let (status, result, _) = back_up(&storage, &key, "yes planted-row | head -c 6000000");
    assert_eq!(result.unwrap(), None);
    let object = storage.object();
    assert_eq!(status.bytes, object.len() as u64);
    assert!(object.starts_with(b"age-encryption.org/v1\n"));
    assert!(!object.windows(11).any(|text| text == b"planted-row"));

    let open = |key: &age::x25519::Identity, object: &[u8]| -> Result<Vec<u8>> {
        let mut data = Vec::new();
        age::Decryptor::new(object)?
            .decrypt(std::iter::once(key as _))?
            .read_to_end(&mut data)?;
        Ok(data)
    };
    let data = open(&key, &object).unwrap();
    assert_eq!(data.len(), 6_000_000);
    assert!(data.starts_with(b"planted-row\nplanted-row\n"));
    assert!(open(&key, &object[..object.len() / 2]).is_err(), "cut off");
    assert!(open(&new_key(), &object).is_err(), "wrong key");
}

#[test]
fn a_backup_that_fails_says_why_and_never_sends_its_end() {
    let key = new_key();
    let storage = Storage::new([]);
    let (_, result, _) = back_up(&storage, &key, "head -c 100000 /dev/zero; exit 1");
    assert_eq!(result.unwrap(), Some(JobProblem::DumpFailed));
    assert!(storage.object().is_empty());

    let storage = Storage::new([Act::Accept, Act::Answer(403)]);
    let (status, result, kept) = back_up(&storage, &key, "head -c 12000000 /dev/zero");
    assert_eq!(result.unwrap(), Some(JobProblem::UploadRefused));
    assert_eq!(status.bytes, 5 * 1024 * 1024);
    assert!(!kept.contains("planted") && !kept.contains("http"), "{kept}");

    let storage = Storage::new([]);
    assert!(
        back_up(&storage, &key, "head -c 100000 /dev/zero; kill -9 $$")
            .1
            .is_err()
    );
    assert!(storage.object().is_empty());
}

/// What storage has, without its two covers.
fn unpacked(storage: &Storage, key: &age::x25519::Identity) -> String {
    let object = storage.object();
    let opened = age::Decryptor::new(&object[..]).unwrap();
    let opened = opened.decrypt(std::iter::once(key as _)).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(opened).read_to_string(&mut text).unwrap();
    text
}

const MYSQL_ROWS: &str =
    "echo '-- MySQL dump 10.13'; yes \"INSERT INTO t VALUES ('planted-row');\" | head -c 6000000; echo;";

#[test]
fn a_dump_of_mysql_is_packed_and_encrypted_and_names_no_account() {
    let (key, storage) = (new_key(), Storage::new([]));
    let script = format!(
        "{MYSQL_ROWS} echo '/*!50013 DEFINER=`shop`@`127.0.0.1` SQL SECURITY DEFINER */'; echo '-- Dump completed on 2026-12-24'"
    );
    let (status, result, _) = back_up_with(DatabaseKind::Mysql, &storage, &key, &script);
    assert_eq!(result.unwrap(), None);
    assert_eq!(status.bytes, storage.object().len() as u64);
    assert!(status.bytes < 600_000, "{}", status.bytes);
    let text = unpacked(&storage, &key);
    assert!(text.len() > 6_000_000 && text.starts_with("-- MySQL dump"));
    assert!(text.ends_with("\n/*!50013  SQL SECURITY DEFINER */\n-- Dump completed on 2026-12-24\n"));
}

#[test]
fn a_dump_of_mysql_without_its_last_line_is_no_backup() {
    let key = new_key();
    let end = "echo '-- Dump completed on 2026-12-24'";
    for (script, expected) in [
        // It says that all is well, and it is not.
        (MYSQL_ROWS.to_owned(), JobProblem::DumpFailed),
        (format!("{MYSQL_ROWS} {end}; echo more"), JobProblem::DumpFailed),
        (format!("{MYSQL_ROWS} {end}; exit 2"), JobProblem::DumpFailed),
        ("exit 0".into(), JobProblem::DumpFailed),
        (
            format!(
                "{MYSQL_ROWS} echo 'mysqldump: Error 1412: Table definition has changed, please retry transaction when dumping table `t` at row: 0' >&2; exit 3"
            ),
            JobProblem::TableChanged,
        ),
        (
            "echo 'mysqldump: Error in field count for table: `t` !  Aborting.' >&2; exit 3".into(),
            JobProblem::TableChanged,
        ),
    ] {
        let storage = Storage::new([]);
        let (_, result, _) = back_up_with(DatabaseKind::Mysql, &storage, &key, &script);
        assert_eq!(result.unwrap(), Some(expected), "{script}");
        assert!(storage.object().is_empty(), "{script}");
    }
    // Killed, or storage says no in the middle.
    let storage = Storage::new([]);
    let killed = format!("{MYSQL_ROWS} kill -9 $$");
    assert!(back_up_with(DatabaseKind::Mysql, &storage, &key, &killed).1.is_err());
    assert!(storage.object().is_empty());
    let storage = Storage::new([Act::Accept, Act::Answer(403)]);
    let random = "head -c 14000000 /dev/urandom";
    let (_, result, _) = back_up_with(DatabaseKind::Mysql, &storage, &key, random);
    assert_eq!(result.unwrap(), Some(JobProblem::UploadRefused));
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
    let status = job(start(1, true).unwrap());
    assert_eq!(
        (status.state, status.database),
        (JobState::Running, DatabaseKind::Mysql)
    );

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

    // A dump only had an account that reads. Its result does not wait for MySQL.
    let status = job(start(2, false).unwrap());
    fixture.server.state.set("inactive");
    fixture.server.damaged.set(true);
    let ended = job(fixture.jobs().status(&status.id).unwrap());
    assert_eq!(ended.problem, Some(JobProblem::Interrupted));
}

#[test]
fn a_public_key_with_a_typing_mistake_starts_nothing() {
    let fixture = Fixture::new();
    let mut request = request(&id(NEW, 1));
    let storage = Storage::new([]);
    request.work = JobWork::BackUp {
        database: database(),
        upload: storage.upload(&format!("age1{}", "q".repeat(58)), 1),
    };
    let start = fixture.jobs().start(&serde_json::to_vec(&request).unwrap());
    assert_eq!(start.unwrap_err().to_string(), "Invalid public key");
    assert_eq!((fixture.started(), fixture.kept()), (0, String::new()));
}

#[test]
fn a_postgresql_dump_asks_only_postgresql() {
    let fixture = Fixture::new();
    let mut status = restore::tests::status(&id(NEW, 1));
    status.kind = JobKind::MeasureDump;
    let result = fixture.jobs().dump(&mut status, &database(), None).unwrap();
    assert_eq!(result, Some(JobProblem::DumpFailed));
    assert_eq!(*fixture.server.calls.borrow(), ["/usr/bin/pg_lsclusters --no-header"]);
}

#[test]
fn the_dump_uses_the_servers_own_version() {
    let command = pg_dump("18", "shop");
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!(
        args[..4],
        ["-u", "postgres", "--", "/usr/lib/postgresql/18/bin/pg_dump"]
    );
    assert_eq!(args[args.len() - 2..], ["--dbname", "shop"]);
    assert!(args.contains(&"--lock-wait-timeout=60s") && args.contains(&"--compress=zstd"));
}

#[test]
fn postgresql_15_cannot_compress_with_zstd() {
    let command = pg_dump("15", "shop");
    assert!(command.get_args().any(|arg| arg == "--format=custom"));
    assert!(!command.get_args().any(|arg| arg.to_string_lossy().contains("compress")));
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
