//! Jobs that go on when the panel or its SSH connection goes away.
//!
//! `start` runs one job in a temporary systemd unit, which calls `run` for the work and `finish`
//! however it ends. The status file is all that is kept, and [`JobStatus`] has no room for a URL,
//! a key or data. Of what apt says it takes only the last lines, and only those of a known shape.
//! The request goes to the unit through a named pipe: arguments, unit files and the journal can be
//! read by others.

use std::cell::{Cell, RefCell};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail, ensure};
use flate2::{Compression, write::GzEncoder};
use mysql::Mysql;
use restore::{Programs, Restore};
use script::Script;
use sokmo_engine::agent::DatabaseIdentity;
use sokmo_engine::copies::{ClearJob, Cleared, JobCleared, NO_SUCH_DATABASE};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{
    JOB_ID_VALID, JobAnswer, JobKind, JobOutput, JobProblem, JobRequest, JobState, JobStatus, JobStep, JobWork,
    SWITCH_NOT_KNOWN, Upload, job_id_time,
};
use upload::{Parts, Sent};

use crate::SYSTEMCTL;
use crate::change::{self, Change, Chosen, Told, Wanted};
use crate::database;
use crate::host::{self, Host, System, private_dir};
use crate::php::{self, Php, extensions};
use crate::redis;
use crate::remote_db::query;
use crate::system::postgres_config::version;

pub mod build;
mod download;
mod mysql;
mod restore;
mod script;
mod upload;

pub use restore::temporary;

const DIR: &str = "/var/lib/sokmo/jobs";
const PIPES: &str = "/run/sokmo-jobs";
const LOCK: &str = "/run/sokmo-jobs.lock";
/// Must stay longer than [`JOB_ID_VALID`], or an ID could run again after its file is gone.
const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const HANDOVER: Duration = Duration::from_secs(15);
const PROGRESS: Duration = Duration::from_secs(5);
/// How often new lines of apt are written. The panel looks every 2 seconds.
const OUTPUT_PAUSE: Duration = Duration::from_secs(1);
/// Far below the time limit of such a job, so it can still do its work after the wait.
const APT_WAIT: Duration = Duration::from_secs(10 * 60);

/// Builds wait only for each other, and the other jobs too.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Jobs,
    Builds,
}

impl Lane {
    /// The agent's command.
    fn name(self) -> &'static str {
        match self {
            Self::Jobs => "job",
            Self::Builds => "build",
        }
    }

    /// The IDs come from the panel, and one can come to both.
    fn unit(self, id: &str) -> String {
        format!("sokmo-{}-{id}.service", self.name())
    }
}

/// Whether this is the unit of a job, or of a step of a build. A site can have a name that begins the same.
pub fn is_job_unit(unit: &str) -> bool {
    let id = [Lane::Jobs, Lane::Builds].iter().find_map(|lane| {
        let rest = unit.strip_prefix(&format!("sokmo-{}-", lane.name()))?;
        rest.strip_suffix(".service")
    });
    unit == build::sandbox::UNIT || id.is_some_and(|id| job_id_time(id).is_some())
}

/// Whether the unit of this job is still there.
pub fn works(host: &impl Host, id: &str) -> Result<bool> {
    unit_works(host, &Lane::Jobs.unit(id))
}

fn unit_works(host: &impl Host, unit: &str) -> Result<bool> {
    let state = host.exec(SYSTEMCTL, &["show", "--property=ActiveState", "--value", unit])?;
    Ok(!matches!(state.trim(), "inactive" | "failed"))
}

/// `finish` is called by units an older version started, so its arguments must not change.
pub fn execute(args: &[&str], data: &[u8]) -> Result<()> {
    let jobs = Jobs {
        host: &System,
        lane: Lane::Jobs,
        dir: DIR.into(),
        pipes: PIPES.into(),
        lock: LOCK.into(),
    };
    execute_in(&jobs, args, data)
}

/// The commands of [`sokmo_engine::build`].
pub fn execute_build(args: &[&str], data: &[u8]) -> Result<()> {
    let root = Path::new(build::DIR);
    if let [verb @ ("log" | "take" | "drop"), id, more @ ..] = args {
        ensure!(data.is_empty(), "Unexpected input");
        job_id_time(id).context("Invalid job ID")?;
        return match (*verb, more) {
            ("log", [from]) => crate::say(&build::log::read(&root.join(format!("jobs/{id}.log")), from.parse()?)?),
            ("take", []) => build::take(root, id),
            ("drop", []) => build::drop_release(root, id),
            _ => bail!("Unknown operation"),
        };
    }
    if args == ["start"] {
        private_dir("/var/lib/sokmo")?;
        private_dir(build::DIR)?;
    }
    let jobs = Jobs {
        host: &System,
        lane: Lane::Builds,
        dir: root.join("jobs"),
        pipes: "/run/sokmo-builds".into(),
        lock: "/run/sokmo-builds.lock".into(),
    };
    execute_in(&jobs, args, data)
}

fn execute_in(jobs: &Jobs<'_, System>, args: &[&str], data: &[u8]) -> Result<()> {
    let answer = match args {
        ["start"] => {
            private_dir("/var/lib/sokmo")?;
            private_dir(jobs.dir.to_str().context("Bad path")?)?;
            private_dir(jobs.pipes.to_str().context("Bad path")?)?;
            jobs.start(data)?
        }
        ["clear"] if jobs.lane == Lane::Jobs => return crate::say(&jobs.clear(data)?),
        [verb @ ("status" | "stop" | "run"), id] if data.is_empty() => {
            job_id_time(id).context("Invalid job ID")?;
            match *verb {
                "status" => jobs.status(id)?,
                "stop" => jobs.stop(id)?,
                _ => return jobs.run(id),
            }
        }
        ["finish", id, result] if data.is_empty() => {
            job_id_time(id).context("Invalid job ID")?;
            return jobs.finish(id, result);
        }
        _ => bail!("Unknown operation"),
    };
    crate::say(&answer)
}

struct Jobs<'a, H> {
    host: &'a H,
    lane: Lane,
    dir: PathBuf,
    pipes: PathBuf,
    lock: PathBuf,
}

impl<H: Host> Jobs<'_, H> {
    fn start(&self, data: &[u8]) -> Result<JobAnswer> {
        // serde's own message can quote the request.
        let request: JobRequest = serde_json::from_slice(data).map_err(|_| anyhow::anyhow!("Invalid job request"))?;
        request.validate()?;
        ensure!(
            request.work.kind().builds() == (self.lane == Lane::Builds),
            "Another command starts this"
        );
        let _lock = host::lock(&self.lock)?;
        if let Some(known) = self.settled(&request.id)? {
            return Ok(JobAnswer::Job(known));
        }
        let now = now();
        let made = Duration::from_millis(job_id_time(&request.id).context("Invalid job ID")?);
        ensure!(
            now.abs_diff(made) <= JOB_ID_VALID,
            "The job ID is not from the last 24 hours. Check the clocks of the panel and this server."
        );
        if let Some(running) = self.sweep(now)? {
            return Ok(JobAnswer::Busy { running });
        }
        self.check(&request.work)?;

        let mut status = JobStatus {
            id: request.id.clone(),
            kind: request.work.kind(),
            state: JobState::Running,
            step: JobStep::Starting,
            started_at: now.as_secs(),
            updated_at: now.as_secs(),
            finished_at: None,
            bytes: 0,
            postgres: None,
            database: request
                .work
                .database()
                .map(|database| database.kind)
                .unwrap_or_default(),
            release: None,
            unsteady: Vec::new(),
            problem: None,
            missing: Vec::new(),
            health: None,
            old_php: None,
            restored: None,
            space: None,
            in_the_way: None,
            output: JobOutput::default(),
            build: None,
            composer: None,
            redis: None,
            redis_jobs: None,
        };
        self.write(&mut status)?;
        if self.launch(&request, data).is_err() {
            self.stop_unit(&request.id)?;
            self.end(&mut status, JobState::Failed, Some(JobProblem::NotStarted))?;
        }
        Ok(self.settled(&request.id)?.map_or(JobAnswer::Unknown, JobAnswer::Job))
    }

    fn status(&self, id: &str) -> Result<JobAnswer> {
        let mut status = self.read(id)?;
        if status.as_ref().is_some_and(|s| s.state == JobState::Running) && !self.alive(id)? {
            // It may have ended, or `start` may still be on its way to the unit.
            let _lock = host::lock(&self.lock)?;
            status = self.settled(id)?;
        }
        Ok(status.map_or(JobAnswer::Unknown, JobAnswer::Job))
    }

    fn stop(&self, id: &str) -> Result<JobAnswer> {
        if self.read(id)?.is_none() {
            return Ok(JobAnswer::Unknown);
        }
        let _lock = host::lock(&self.lock)?;
        if self.settled(id)?.is_some_and(|s| s.state == JobState::Running) {
            host::replace(self.stopping(id), b"", 0o600)?;
            self.stop_unit(id)?;
        }
        Ok(self.settled(id)?.map_or(JobAnswer::Unknown, JobAnswer::Job))
    }

    /// Removes the temporary database and login of a job that is over, for a record that nobody can read. It
    /// never touches a finished copy: [`restore::clean`] would.
    fn clear(&self, data: &[u8]) -> Result<JobCleared> {
        let request: ClearJob = serde_json::from_slice(data).map_err(|_| anyhow!("Invalid request"))?;
        ensure!(request.valid(), "Invalid request");
        // No job begins meanwhile.
        let _lock = host::lock(&self.lock)?;
        self.known(&request.database)?;
        let state = if self.alive(&request.id)? {
            Cleared::Working
        } else if request.database.kind == DatabaseKind::Postgresql {
            restore::clear(self.host, &request.id, &request.database)?
        } else if mysql::left(self.host, &request.id)? {
            // Neither its account nor its copy says for which site the job worked. The next job removes both.
            Cleared::Unproven
        } else {
            Cleared::Gone
        };
        Ok(JobCleared { state })
    }

    /// The unit's work. An error or a signal leaves the result to [`Jobs::finish`].
    fn run(&self, id: &str) -> Result<()> {
        self.inside(id)?;
        let request = self.receive(id)?;
        let mut status = self.read(id)?.context("Unknown job")?;
        ensure!(status.state == JobState::Running, "The job has ended");
        status.step = match request.work {
            JobWork::MeasureDump { .. } | JobWork::BackUp { .. } => JobStep::Dumping,
            JobWork::InstallPhp { .. }
            | JobWork::InstallDatabase { .. }
            | JobWork::ChangePhp { .. }
            | JobWork::SetRedis { .. } => JobStep::Installing,
            JobWork::RemovePhp { .. } | JobWork::RemoveRedis { .. } => JobStep::Removing,
            JobWork::RestoreDatabase { .. } => JobStep::ReadingBackup,
            JobWork::SwitchDatabase { .. } => JobStep::SwitchingDatabase,
            JobWork::RemoveCopy { .. } => JobStep::RemovingDatabase,
            JobWork::Build(_) => JobStep::GettingCode,
            JobWork::SetComposer { .. } => JobStep::GettingComposer,
        };
        self.write(&mut status)?;
        let _extensions = match status.kind.changes_packages() {
            true => Some(extensions::lock(self.host)?),
            false => None,
        };
        let problem = match &request.work {
            JobWork::MeasureDump { database } => self.dump(&mut status, database, None)?,
            JobWork::BackUp { database, upload } => self.dump(&mut status, database, Some(upload))?,
            JobWork::InstallPhp { version } => self.packages(&mut status, |php| php.install(*version))?,
            JobWork::InstallDatabase { program, version } => {
                let mut space = None;
                let problem = self.packages(&mut status, |php| {
                    database::install(self.host, php, *program, version, &mut space)
                })?;
                status.space = space;
                if problem == Some(JobProblem::ForeignDatabase) {
                    status.in_the_way = database::in_the_way(self.host, *program)?;
                }
                problem
            }
            JobWork::RemovePhp { version } => self.packages(&mut status, |php| php.remove(*version))?,
            work @ JobWork::ChangePhp { version, .. } => {
                let wanted = wanted(work).context("Not a change")?;
                let change = Change::new(self.host, self.lane.unit(id));
                let again = !wanted.again.is_empty();
                // Somebody can have repaired it since the panel asked.
                let mut nothing = false;
                let held = match again {
                    true => problem(change.hold_back(&wanted).map(|some| nothing = !some))?,
                    false => None,
                };
                let mut missing = Vec::new();
                let added = match held {
                    None if nothing => None,
                    None => self.packages(&mut status, |php| {
                        php.install(*version)?;
                        let extensions = change::wanted_extensions(self.host, &wanted)?;
                        match again {
                            true => php.renew_extensions(*version, extensions, &mut missing),
                            false => php.add_extensions(*version, extensions, &mut missing),
                        }
                    })?,
                    failed => failed,
                };
                status.missing = missing;
                match added {
                    None if nothing => None,
                    None => {
                        php::go_on()?;
                        problem(change.run(&wanted, &mut |told| self.tell(&mut status, told)))?
                    }
                    failed => failed,
                }
            }
            work @ (JobWork::RestoreDatabase { .. } | JobWork::SwitchDatabase { .. } | JobWork::RemoveCopy { .. }) => {
                self.restore(&mut status, work)?
            }
            JobWork::Build(work) => self.build(&request).run(&mut status, work)?,
            JobWork::SetComposer { version, newest } => {
                self.build(&request)
                    .set_composer(&mut status, version.as_deref(), newest.as_deref())?
            }
            JobWork::SetRedis { site, owner, limit_mb } => self.set_redis(&mut status, *site, owner, *limit_mb)?,
            JobWork::RemoveRedis {
                site,
                owner,
                only_begun,
            } => {
                let left = &mut status.redis_jobs;
                problem(redis::remove(self.host, *site, owner, *only_begun, left))?
            }
        };
        let problem = self.cause(&status, problem)?;
        let state = if problem.is_some() {
            JobState::Failed
        } else {
            JobState::Succeeded
        };
        self.end(&mut status, state, problem)
    }

    fn set_redis(&self, status: &mut JobStatus, site: u64, owner: &str, limit_mb: u32) -> Result<Option<JobProblem>> {
        let wanted = redis::Wanted { site, owner, limit_mb };
        let (mut ready, mut space) = (None, None);
        let problem = self.packages(status, |php| {
            ready = Some(redis::set(self.host, php, &wanted, &mut space)?);
            Ok(())
        })?;
        (status.redis, status.space) = (ready, space);
        Ok(problem)
    }

    /// The folder with everything of builds.
    fn root(&self) -> &Path {
        self.dir.parent().unwrap_or(&self.dir)
    }

    fn build<'b>(&'b self, request: &'b JobRequest) -> build::Build<'b, H> {
        build::Build {
            host: self.host,
            root: self.root(),
            id: &request.id,
            unit: self.lane.unit(&request.id),
            limits: request.limits,
            jobs: self,
        }
    }

    /// Works with packages, and keeps the last lines that apt said in the status meanwhile.
    fn packages(
        &self,
        status: &mut JobStatus,
        work: impl FnOnce(&Php<'_, H>) -> Result<()>,
    ) -> Result<Option<JobProblem>> {
        let watched = RefCell::new((status, Instant::now(), false));
        let hear = |line: Option<&str>| {
            let (status, written, news) = &mut *watched.borrow_mut();
            *news |= line.is_some_and(|line| status.output.push(line));
            if *news && written.elapsed() >= OUTPUT_PAUSE {
                // Without room on the disk apt still has to finish.
                let _ = self.write(status);
                (*written, *news) = (Instant::now(), false);
            }
        };
        problem(work(&Php::new(self.host, APT_WAIT).heard_by(&hear)))
    }

    fn tell(&self, status: &mut JobStatus, told: Told) -> Result<()> {
        match told {
            Told::Step(step) => status.step = step,
            Told::Missing(names) => status.missing = names,
            Told::Health(answer) => status.health = answer,
            Told::OldPhp(left) => status.old_php = Some(left),
        }
        self.write(status)
    }

    fn dump(
        &self,
        status: &mut JobStatus,
        database: &DatabaseIdentity,
        upload: Option<&Upload>,
    ) -> Result<Option<JobProblem>> {
        if database.kind != DatabaseKind::Postgresql {
            return self.dump_mysql(status, database, upload);
        }
        let Ok(version) = version(self.host) else {
            return Ok(Some(JobProblem::DumpFailed));
        };
        status.postgres = version.parse().ok();
        let command = pg_dump(&version, &database.name);
        match upload {
            Some(upload) => self.back_up(status, command, upload),
            None => dump(command, &mut io::sink(), |bytes| {
                status.bytes = bytes;
                self.write(status)
            }),
        }
    }

    fn dump_mysql(
        &self,
        status: &mut JobStatus,
        database: &DatabaseIdentity,
        upload: Option<&Upload>,
    ) -> Result<Option<JobProblem>> {
        let id = status.id.clone();
        let mysql = Mysql {
            host: self.host,
            bin: "/usr/bin",
            id: &id,
            database,
        };
        let Ok(source) = mysql.prepare() else {
            return Ok(Some(JobProblem::DumpFailed));
        };
        (status.release, status.unsteady) = (Some(source.release), source.unsteady);
        let result = match upload {
            Some(upload) => self.back_up(status, mysql.dump()?, upload),
            None => {
                let size = Cell::new(0);
                let problem = dump_script(mysql.dump()?, &mut Counted(&size), |_| {
                    status.bytes = size.get();
                    self.write(status)
                });
                status.bytes = size.get();
                problem
            }
        };
        // The account that is left when this fails can only read, and the next job removes it.
        let _ = mysql::clean(self.host, database.kind);
        result
    }

    /// Data leaves this process encrypted or not at all.
    fn back_up(&self, status: &mut JobStatus, command: Command, upload: &Upload) -> Result<Option<JobProblem>> {
        let sent = Sent::default();
        let recipient = recipient(upload)?;
        let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as _))?;
        let result = (|| {
            let mut sealed = encryptor.wrap_output(Parts::new(upload, &sent))?;
            let postgresql = status.database == DatabaseKind::Postgresql;
            let tell = |_| {
                status.bytes = sent.bytes.get();
                self.write(status)
            };
            let problem = if postgresql {
                dump(command, &mut sealed, tell)?
            } else {
                dump_script(command, &mut sealed, tell)?
            };
            if problem.is_none() {
                sealed.finish()?.finish()?;
            }
            Ok(problem)
        })();
        status.bytes = sent.bytes.get();
        // When storage fails, the dump fails too. Storage is the reason to report.
        sent.problem.get().map_or(result, |problem| Ok(Some(problem)))
    }

    /// An error means that a switch may have happened. [`Jobs::cut_off`] finds out, as soon as
    /// PostgreSQL answers.
    fn restore(&self, status: &mut JobStatus, work: &JobWork) -> Result<Option<JobProblem>> {
        let (database, otherwise) = match work {
            JobWork::RestoreDatabase { database, .. } => (database, JobProblem::RestoreFailed),
            JobWork::SwitchDatabase { database, .. } => (database, JobProblem::SwitchFailed),
            JobWork::RemoveCopy { database, .. } => (database, JobProblem::RemoveFailed),
            _ => return Ok(Some(JobProblem::Unknown)),
        };
        let id = status.id.clone();
        let tested = match work {
            JobWork::RestoreDatabase { database, download, .. } if database.kind != DatabaseKind::Postgresql => {
                let mysql = Mysql {
                    host: self.host,
                    bin: "/usr/bin",
                    id: &id,
                    database,
                };
                Some(mysql.test(status, download, &mut |status| self.write(status)))
            }
            _ => None,
        };
        let result = tested.unwrap_or_else(|| {
            // Without a cluster that is online, nothing begins.
            let Ok(version) = version(self.host) else {
                return Ok(Some(otherwise));
            };
            let restore = Restore {
                host: self.host,
                programs: Programs::of(&version),
                version: version.parse()?,
                id: &id,
                database,
            };
            match work {
                JobWork::RestoreDatabase { download, keep_as, .. } => {
                    restore.run(status, download, keep_as.as_deref(), &mut |status| self.write(status))
                }
                JobWork::SwitchDatabase { copy, keep_as, .. } => restore.switch(copy, keep_as),
                JobWork::RemoveCopy { copy, job, .. } => restore.remove(copy, job.as_deref()),
                _ => Ok(None),
            }
        });
        let problem = match result {
            Ok(problem) => problem,
            Err(_) if status.kind == JobKind::SwitchDatabase && restore::switch_happened(self.host, &id)? => None,
            Err(_) => Some(otherwise),
        };
        if problem.is_some() {
            // A stop ends every process of the unit at once. If that is why a program failed, this
            // one is gone before it can call that a problem.
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(problem)
    }

    /// systemd calls this after the unit ended for any reason, with its own word for it.
    fn finish(&self, id: &str, result: &str) -> Result<()> {
        self.inside(id)?;
        let Some(mut status) = self.read(id)? else {
            return Ok(());
        };
        if status.state != JobState::Running {
            return Ok(());
        }
        // Visitors come first: apt can wait.
        // While the server stops, the files go back and the next start does the rest.
        if status.kind == JobKind::ChangePhp
            && change::repair_all(self.host).is_err()
            && !change::server_stops(self.host)
        {
            return self.end(&mut status, JobState::Failed, Some(JobProblem::PhpNotRestored));
        }
        self.repair(&status);
        let of_build = match self.lane {
            Lane::Jobs => None,
            Lane::Builds => build::out_of_memory(self.host)?,
        };
        self.cut_off(
            &mut status,
            match result {
                "timeout" => JobProblem::TimeLimit,
                _ if of_build == Some(true) => JobProblem::MemoryLimit,
                _ if of_build == Some(false) => JobProblem::ServerMemory,
                _ if self.out_of_memory(id)? => JobProblem::MemoryLimit,
                _ => JobProblem::Interrupted,
            },
        )
    }

    /// The kernel may end only the dump or apt, which then looks like an error of their own.
    fn cause(&self, status: &JobStatus, problem: Option<JobProblem>) -> Result<Option<JobProblem>> {
        // In a change, only apt runs in this unit. PHP has units of its own.
        let own = status.kind != JobKind::ChangePhp || status.step == JobStep::Installing;
        if problem.is_some() && own && self.out_of_memory(&status.id)? {
            self.repair(status);
            return Ok(Some(JobProblem::MemoryLimit));
        }
        // At a shutdown, systemd ends such a job before PostgreSQL, but not before MySQL or MariaDB.
        let hurt = matches!(
            status.kind,
            JobKind::ChangePhp | JobKind::SetRedis | JobKind::RemoveRedis
        ) || status.database != DatabaseKind::Postgresql
            || self.lane == Lane::Builds;
        if problem.is_some() && hurt && change::server_stops(self.host) {
            return Ok(Some(JobProblem::Interrupted));
        }
        Ok(problem)
    }

    /// A killed dpkg leaves apt broken. The result matters more than the repair, which the next PHP
    /// job tries again.
    fn repair(&self, status: &JobStatus) {
        let begun = status.kind != JobKind::ChangePhp || status.step == JobStep::Installing;
        if status.kind.changes_packages() && begun {
            if status.kind == JobKind::InstallDatabase && database::repair(self.host).is_err() {
                return;
            }
            let _ = Php::new(self.host, Duration::ZERO).repair();
        }
    }

    /// Whether the kernel ended a process of this unit because the unit reached its limit.
    fn out_of_memory(&self, id: &str) -> Result<bool> {
        let path = format!("/sys/fs/cgroup/system.slice/{}/memory.events", self.lane.unit(id));
        let events = self.host.config(&path)?.unwrap_or_default();
        Ok(events
            .lines()
            .any(|line| line.strip_prefix("oom_kill ").is_some_and(|count| count != "0")))
    }

    /// Only the job's own unit has its limits, and only it may write a result.
    fn inside(&self, id: &str) -> Result<()> {
        let group = self.host.config("/proc/self/cgroup")?.unwrap_or_default();
        ensure!(
            group.contains(&format!("/{}", self.lane.unit(id))),
            "Runs only inside its unit"
        );
        Ok(())
    }

    /// The status, corrected if the unit ended without a result. The caller holds the lock.
    fn settled(&self, id: &str) -> Result<Option<JobStatus>> {
        if !self.read(id)?.is_some_and(|s| s.state == JobState::Running) || self.alive(id)? {
            return self.read(id);
        }
        // The unit can have written its result between the two checks.
        let mut status = self.read(id)?;
        if let Some(status) = status.as_mut().filter(|s| s.state == JobState::Running) {
            self.cut_off(status, JobProblem::Interrupted)?;
        }
        Ok(status)
    }

    /// Removes old files and what killed writers left. Returns a job that still runs, if any.
    fn sweep(&self, now: Duration) -> Result<Option<String>> {
        let mut remove = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            let name = path.file_name().and_then(|name| name.to_str());
            // The log of a build. The panel can still be reading it.
            let log = name.and_then(|name| job_id_time(name.strip_suffix(".log")?));
            if log.is_some_and(|made| now.saturating_sub(Duration::from_millis(made)) <= KEEP) {
                continue;
            }
            let id = name
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|id| Some((id, Duration::from_millis(job_id_time(id)?))));
            if let Some((id, made)) = id {
                // One damaged file must not block every later job.
                let status = if self.read(id).is_ok() { self.settled(id)? } else { None };
                if status.as_ref().is_some_and(|s| s.state == JobState::Running) {
                    return Ok(Some(id.into()));
                }
                // The end of a switch can come days later, and the panel has not heard of it then.
                let ended = Duration::from_secs(status.and_then(|s| s.finished_at).unwrap_or(0));
                if now.saturating_sub(made.max(ended)) <= KEEP {
                    continue;
                }
            }
            remove.push(path);
        }
        for path in remove {
            fs::remove_file(path)?;
        }
        Ok(None)
    }

    fn check(&self, work: &JobWork) -> Result<()> {
        let database = match work {
            JobWork::MeasureDump { database } => database,
            JobWork::BackUp { database, upload } => {
                recipient(upload)?;
                database
            }
            JobWork::RestoreDatabase { database, .. }
            | JobWork::SwitchDatabase { database, .. }
            | JobWork::RemoveCopy { database, .. } => database,
            JobWork::InstallPhp { .. } | JobWork::RemovePhp { .. } => return php::supported(self.host),
            JobWork::InstallDatabase { program, .. } => return database::supported(self.host, *program),
            work @ JobWork::ChangePhp { .. } => {
                return change::check(self.host, &wanted(work).context("Not a change")?);
            }
            JobWork::Build(work) => {
                build::known(self.host, work)?;
                build::prepare(self.host, self.root(), work.frontend.is_some())?;
                return build::keep(self.host, self.root(), work);
            }
            JobWork::SetComposer { .. } => return build::prepare(self.host, self.root(), false),
            JobWork::SetRedis { site, owner, .. } | JobWork::RemoveRedis { site, owner, .. } => {
                return redis::check(self.host, *site, owner);
            }
        };
        self.known(database)
    }

    /// The same mark that guards a site's database everywhere else.
    fn known(&self, database: &DatabaseIdentity) -> Result<()> {
        if database.kind != DatabaseKind::Postgresql {
            return database::sites::known(self.host, database).context(NO_SUCH_DATABASE);
        }
        let DatabaseIdentity { name, owner, .. } = database;
        let sql = format!(
            "SELECT count(*) FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba \
             WHERE d.datname = '{name}' AND r.rolname = '{name}' \
             AND shobj_description(r.oid, 'pg_authid') = 'sokmo:{owner}';"
        );
        ensure!(query(self.host, "postgres", &sql)?.trim() == "1", NO_SUCH_DATABASE);
        Ok(())
    }

    fn launch(&self, request: &JobRequest, data: &[u8]) -> Result<()> {
        // Left by an agent that was killed on the way.
        for entry in fs::read_dir(&self.pipes)? {
            fs::remove_file(entry?.path())?;
        }
        let pipe = self.pipes.join(&request.id);
        let name = std::ffi::CString::new(pipe.as_os_str().as_bytes())?;
        if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let args = unit_args(
            request,
            if self.lane == Lane::Builds {
                self.root()
            } else {
                &self.dir
            },
        );
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let result = self
            .host
            .exec("/usr/bin/systemd-run", &args)
            .and_then(|_| hand_over(&pipe, data));
        fs::remove_file(&pipe)?;
        result
    }

    fn receive(&self, id: &str) -> Result<JobRequest> {
        let mut data = Vec::new();
        // Ends the process if nobody writes: the agent that started it was killed.
        unsafe { libc::alarm(2 * HANDOVER.as_secs() as libc::c_uint) };
        File::open(self.pipes.join(id))?.read_to_end(&mut data)?;
        unsafe { libc::alarm(0) };
        let request: JobRequest = serde_json::from_slice(&data).map_err(|_| anyhow::anyhow!("Invalid job request"))?;
        request.validate()?;
        ensure!(request.id == id, "Wrong job");
        Ok(request)
    }

    fn alive(&self, id: &str) -> Result<bool> {
        unit_works(self.host, &self.lane.unit(id))
    }

    fn stop_unit(&self, id: &str) -> Result<()> {
        // 5: the unit is already gone.
        self.host.run(SYSTEMCTL, &["stop", &self.lane.unit(id)], &[], &[0, 5])?;
        Ok(())
    }

    fn cut_off(&self, status: &mut JobStatus, problem: JobProblem) -> Result<()> {
        if matches!(status.kind, JobKind::SetRedis | JobKind::RemoveRedis)
            && let Err(error) = redis::settle(self.host)
        {
            eprintln!("Cannot look at the Redis of the sites: {error:#}");
        }
        // It can have happened just before the end.
        let done = match status.kind {
            JobKind::SwitchDatabase => {
                restore::switch_happened(self.host, &status.id).map_err(|_| anyhow!(SWITCH_NOT_KNOWN))?
            }
            JobKind::SetComposer => build::composer_changed(self.host, self.root(), status),
            _ => false,
        };
        if done {
            self.end(status, JobState::Succeeded, None)
        } else if self.stopping(&status.id).exists() {
            self.end(status, JobState::Stopped, None)
        } else {
            self.end(status, JobState::Failed, Some(problem))
        }
    }

    fn end(&self, status: &mut JobStatus, state: JobState, problem: Option<JobProblem>) -> Result<()> {
        // Before the result: without one, this is tried again.
        if state != JobState::Succeeded {
            match (status.kind, status.database) {
                (JobKind::RestoreDatabase, DatabaseKind::Postgresql) => restore::clean(self.host, &status.id)?,
                (_, DatabaseKind::Postgresql) => {}
                (JobKind::RestoreDatabase, program) => mysql::clean(self.host, program)?,
                // An account that can only read is no reason to keep the result back.
                (_, program) => drop(mysql::clean(self.host, program)),
            }
        }
        if self.lane == Lane::Builds {
            build::clean(self.host, self.root())?;
            if state != JobState::Succeeded {
                build::drop_release(self.root(), &status.id)?;
            }
            // No reason to lose what is made. The next build tries it again.
            if let Err(error) = build::tidy(self.host, self.root()) {
                build::note(
                    self.root(),
                    status,
                    &format!("Could not clean up the kept packages: {error:#}"),
                );
            }
        }
        status.state = state;
        status.problem = problem;
        status.finished_at = Some(now().as_secs());
        self.write(status)
    }

    fn write(&self, status: &mut JobStatus) -> Result<()> {
        status.updated_at = now().as_secs();
        host::replace(self.path(&status.id), &serde_json::to_vec(status)?, 0o600)
    }

    fn read(&self, id: &str) -> Result<Option<JobStatus>> {
        match fs::read(self.path(id)) {
            Ok(data) => Ok(Some(serde_json::from_slice(&data).context("Damaged job status")?)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Tells a requested stop from any other end. The next job's start removes it.
    fn stopping(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.stop"))
    }
}

fn wanted(work: &JobWork) -> Option<Wanted<'_>> {
    match work {
        JobWork::ChangePhp {
            site,
            owner,
            version,
            settings,
            extensions,
            health_path,
        } => Some(Wanted {
            site: *site,
            owner,
            version: *version,
            settings: *settings,
            extensions: extensions.map(|choice| Chosen {
                on: choice.on,
                until: choice.minutes.map(|minutes| now().as_secs() + u64::from(minutes) * 60),
            }),
            again: extensions.map(|choice| choice.again).unwrap_or_default(),
            health_path,
        }),
        _ => None,
    }
}

/// The reason a PHP job failed. Any other error means that it was stopped from outside.
fn problem(result: Result<()>) -> Result<Option<JobProblem>> {
    match result {
        Ok(()) => Ok(None),
        Err(error) => Ok(Some(error.downcast()?)),
    }
}

fn now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

fn unit_args(request: &JobRequest, dir: &Path) -> Vec<String> {
    let id = &request.id;
    let limits = request.limits;
    let builds = request.work.kind().builds();
    let lane = if builds { Lane::Builds } else { Lane::Jobs };
    let mut args = vec![
        "--quiet".into(),
        "--collect".into(),
        format!("--unit={}", lane.unit(id)),
        "--description=Sokmo job".into(),
        "--service-type=exec".into(),
    ];
    args.extend(
        [
            format!(
                "ExecStopPost=/usr/sbin/sokmo-agent {} finish {id} ${{SERVICE_RESULT}}",
                lane.name()
            ),
            format!("RuntimeMaxSec={}", limits.seconds),
            // The steps of a build have that limit, in units of their own.
            format!("MemoryMax={}M", if builds { 256 } else { limits.memory_mib }),
            "MemorySwapMax=0".into(),
            // The kernel ends the largest process and the job then ends by itself. If systemd ended
            // the rest at once, `job finish` could start before that memory is free, and be killed too.
            "OOMPolicy=continue".into(),
            format!("LimitFSIZE={}M", limits.file_mib),
            // A core file would hold the request and data.
            "LimitCORE=0".into(),
            "Nice=10".into(),
            "CPUWeight=20".into(),
            "IOWeight=20".into(),
            // Other programs' messages can hold names and data.
            "StandardOutput=null".into(),
            "StandardError=null".into(),
            // At shutdown the job ends first, so it is not reported as a PostgreSQL error.
            // Not MySQL: systemd would let its start wait for the end of a stopped job, which waits for it.
            "After=postgresql.service".into(),
        ]
        .into_iter()
        .chain(if request.work.kind().changes_packages() {
            // apt gets the same rights as from unattended-upgrades: packages write everywhere and
            // run their own scripts. Only the agent hears of a stop, and lets dpkg finish.
            vec![
                "KillMode=mixed".into(),
                "TimeoutStopSec=600".into(),
                "TasksMax=512".into(),
            ]
        } else {
            vec![
                // A build has a folder with thousands of files to remove.
                format!("TimeoutStopSec={}", if builds { 60 } else { 20 }),
                "TasksMax=32".into(),
                "ProtectSystem=strict".into(),
                format!("ReadWritePaths={}", dir.display()),
                "ProtectHome=yes".into(),
            ]
        })
        .map(|property: String| format!("--property={property}")),
    );
    args.extend(["/usr/sbin/sokmo-agent", lane.name(), "run", id].map(String::from));
    args
}

fn hand_over(pipe: &Path, data: &[u8]) -> Result<()> {
    let deadline = Instant::now() + HANDOVER;
    let mut writer = loop {
        // Without a reader this fails at once; a plain open would wait for ever.
        match OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(pipe)
        {
            Ok(writer) => break writer,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error.into()),
        }
    };
    ensure!(
        unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, 0) } == 0,
        "Could not prepare the pipe"
    );
    Ok(writer.write_all(data)?)
}

/// PostgreSQL refuses a `pg_dump` older than itself, so take the one that came with it.
fn pg_dump(version: &str, database: &str) -> Command {
    let mut command = Command::new("/usr/sbin/runuser");
    command.args(["-u", "postgres", "--"]);
    command.arg(format!("/usr/lib/postgresql/{version}/bin/pg_dump"));
    command.args(["--format=custom", "--lock-wait-timeout=60s"]);
    // 15 knows only gzip, which it uses by itself.
    if version != "15" {
        command.arg("--compress=zstd");
    }
    command.args(["--no-password", "--port=5432", "--dbname", database]);
    command
}

// The newer post-quantum keys need age 1.3, and a backup must open with the age that Ubuntu has.
#[expect(deprecated)]
fn recipient(upload: &Upload) -> Result<age::x25519::Recipient> {
    upload
        .recipient
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid public key"))
}

/// Passes on and counts what the command prints. An error means that the command was stopped
/// from outside, or that `out` takes no more.
fn dump(
    mut command: Command,
    out: &mut impl Write,
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<Option<JobProblem>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().context("no output")?;
    let mut stderr = child.stderr.take().context("no errors")?;
    let mut fds = [stdout.as_raw_fd(), stderr.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let (mut bytes, mut errors) = (0, Vec::new());
    let mut buffer = vec![0; 64 * 1024];
    let mut reported = Instant::now();
    // Both pipes are read in turn, or a full one would block the command for ever.
    while fds.iter().any(|entry| entry.fd >= 0) {
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } < 0 {
            let error = std::io::Error::last_os_error();
            ensure!(error.kind() == ErrorKind::Interrupted, error);
            continue;
        }
        if fds[0].revents != 0 {
            match stdout.read(&mut buffer)? {
                0 => fds[0].fd = -1,
                read => {
                    out.write_all(&buffer[..read])?;
                    bytes += read as u64;
                }
            }
        }
        if fds[1].revents != 0 {
            match stderr.read(&mut buffer)? {
                0 => fds[1].fd = -1,
                read if errors.len() < buffer.len() => errors.extend_from_slice(&buffer[..read]),
                _ => {}
            }
        }
        if reported.elapsed() >= PROGRESS {
            progress(bytes)?;
            reported = Instant::now();
        }
    }
    let code = child.wait()?.code();
    progress(bytes)?;
    let errors = String::from_utf8_lossy(&errors);
    // runuser reports a signal as 128 and more; pg_dump ends with 1 and this message.
    ensure!(
        code.is_some_and(|code| code < 128) && !errors.contains("terminated by user"),
        "The dump was stopped"
    );
    Ok(match code {
        Some(0) if bytes > 0 => None,
        // mysqldump: "Table definition has changed, please retry transaction", or it counts the columns.
        _ if ["Table definition has changed", "Error in field count"]
            .iter()
            .any(|words| errors.contains(words)) =>
        {
            Some(JobProblem::TableChanged)
        }
        // pg_dump's own words. The server's part of the message depends on its language.
        _ if errors.contains("Query was: LOCK TABLE") => Some(JobProblem::TableLocked),
        _ => Some(JobProblem::DumpFailed),
    })
}

/// [`dump`] for `mysqldump`, which writes text. Its last line must be there, whatever its exit code is:
/// without that, a part of the database would look like all of it.
fn dump_script(
    command: Command,
    out: &mut impl Write,
    progress: impl FnMut(u64) -> Result<()>,
) -> Result<Option<JobProblem>> {
    let closed = Cell::new(false);
    // Low, because the sites need the processor more than storage needs the room.
    let mut packed = GzEncoder::new(Tap { out, closed: &closed }, Compression::new(3));
    let mut script = Script::keep(&mut packed);
    let problem = dump(command, &mut script, progress);
    let whole = script.whole();
    match problem {
        Ok(None) if whole => {
            script.finish()?;
            packed.finish()?;
            Ok(None)
        }
        other => {
            closed.set(true);
            Ok(other?.or(Some(JobProblem::DumpFailed)))
        }
    }
}

/// gzip writes an end also when it is thrown away. A dump that failed must get none, and what cannot be
/// sent is not sent again.
struct Tap<'a, W> {
    out: W,
    closed: &'a Cell<bool>,
}

impl<W: Write> Write for Tap<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.closed.get() {
            return Err(ErrorKind::BrokenPipe.into());
        }
        let result = self.out.write(data);
        self.closed.set(result.is_err());
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Counts bytes and drops them.
struct Counted<'a>(&'a Cell<u64>);

impl Write for Counted<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.set(self.0.get() + data.len() as u64);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
