use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::job::{JobAnswer, JobKind, JobProblem, JobState, JobStatus, JobStep, SWITCH_NOT_KNOWN};

use super::{Jobs, Lane, build, mysql, now, restore};
use crate::host::{self, Host};
use crate::php::Php;
use crate::{change, database, redis};

// A poll can already hold the lock when a start arrives. Leave most of the panel's 60 seconds for launch.
const CLEANUP_BUDGET: Duration = Duration::from_secs(15);

#[derive(Clone, Copy)]
pub(super) enum Cleanup {
    /// Part of the job itself, which has a time limit of its own. A large database can take long to go.
    Work,
    Unit,
    Until(Instant),
}

impl Cleanup {
    pub(super) fn locked() -> Self {
        Self::Until(clock() + CLEANUP_BUDGET)
    }

    pub(super) fn seconds(self) -> Result<String> {
        let deadline = match self {
            // No limit for timeout.
            Self::Work => return Ok("0".into()),
            Self::Unit => return Ok("60".into()),
            Self::Until(deadline) => deadline,
        };
        // Leave time for timeout's --kill-after=2, and never ask for no limit.
        let seconds = deadline.saturating_duration_since(clock()).as_secs().saturating_sub(2);
        anyhow::ensure!(seconds > 0, "No time left for clean-up");
        Ok(seconds.to_string())
    }
}

fn clock() -> Instant {
    #[cfg(test)]
    if let Some(time) = super::tests::sweep::TIME.get() {
        return time;
    }
    Instant::now()
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Pending {
    Restore(DatabaseKind),
    Switch,
}

impl std::fmt::Display for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Restore(kind) => JobProblem::RestoreCleanup.message_for(*kind),
            Self::Switch => SWITCH_NOT_KNOWN,
        })
    }
}

impl<H: Host> Jobs<'_, H> {
    /// systemd calls this after the unit ended for any reason, with its own word for it.
    pub(super) fn finish(&self, id: &str, result: &str) -> Result<()> {
        self.inside(id)?;
        let Some(mut status) = self.read(id)? else {
            return Ok(());
        };
        if status.state != JobState::Running {
            return Ok(());
        }
        // Visitors come first: apt can wait.
        // While the server stops, the files go back and the next start does the rest.
        if status.kind == JobKind::ChangePhp {
            match change::repair_readable(self.host) {
                // Without a marker the live site was not touched yet, but a trial of it can be left.
                Ok(unreadable) => unreadable.iter().for_each(|why| eprintln!("Not looked at: {why}")),
                Err(_) if change::server_stops(self.host) => {}
                Err(_) => return self.end(&mut status, JobState::Failed, Some(JobProblem::PhpNotRestored)),
            }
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
            Cleanup::Unit,
        )
    }

    /// The kernel may end only the dump or apt, which then looks like an error of their own.
    pub(super) fn cause(&self, status: &JobStatus, problem: Option<JobProblem>) -> Result<Option<JobProblem>> {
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

    pub(super) fn status(&self, id: &str) -> Result<JobAnswer> {
        let mut status = self.read(id)?;
        if status.as_ref().is_some_and(|s| s.state == JobState::Running) && !self.alive(id)? {
            // It may have ended, or `start` may still be on its way to the unit.
            let _lock = host::lock(&self.lock)?;
            status = self.settled(id, Cleanup::locked())?;
        }
        Ok(status.map_or(JobAnswer::Unknown, JobAnswer::Job))
    }

    pub(super) fn stop(&self, id: &str) -> Result<JobAnswer> {
        if self.read(id)?.is_none() {
            return Ok(JobAnswer::Unknown);
        }
        let _lock = host::lock(&self.lock)?;
        if self.read(id)?.is_some_and(|s| s.state == JobState::Running) {
            host::replace(self.stopping(id), b"", 0o600)?;
            if self.alive(id)? {
                self.stop_unit(id)?;
            }
        }
        Ok(self
            .settled(id, Cleanup::locked())?
            .map_or(JobAnswer::Unknown, JobAnswer::Job))
    }

    /// The status, corrected if the unit ended without a result. The caller holds the lock.
    pub(super) fn settled(&self, id: &str, cleanup: Cleanup) -> Result<Option<JobStatus>> {
        match self.read(id)? {
            Some(status) if status.state == JobState::Running => self.settle_running(id, cleanup).map(Some),
            other => Ok(other),
        }
    }

    pub(super) fn settle_running(&self, id: &str, cleanup: Cleanup) -> Result<JobStatus> {
        let alive = self.alive(id)?;
        // The unit can have written its result between the two checks.
        let mut status = self.read(id)?.context("Missing job status")?;
        if !alive && status.state == JobState::Running {
            self.cut_off(&mut status, JobProblem::Interrupted, cleanup)?;
        }
        Ok(status)
    }

    fn cut_off(&self, status: &mut JobStatus, problem: JobProblem, cleanup: Cleanup) -> Result<()> {
        if matches!(status.kind, JobKind::SetRedis | JobKind::RemoveRedis)
            && let Err(error) = redis::settle(self.host)
        {
            eprintln!("Cannot look at the Redis of the sites: {error:#}");
        }
        // It can have happened just before the end.
        let done = match status.kind {
            JobKind::SwitchDatabase => {
                restore::switch_happened(self.host, &status.id, cleanup).map_err(|_| anyhow!(Pending::Switch))?
            }
            JobKind::SetComposer => build::composer_changed(self.host, self.root(), status),
            _ => false,
        };
        if done {
            self.end_with(status, JobState::Succeeded, None, cleanup)
        } else if self.stopping(&status.id).exists() {
            self.end_with(status, JobState::Stopped, None, cleanup)
        } else {
            self.end_with(status, JobState::Failed, Some(problem), cleanup)
        }
    }

    pub(super) fn end(&self, status: &mut JobStatus, state: JobState, problem: Option<JobProblem>) -> Result<()> {
        self.end_with(status, state, problem, Cleanup::Unit)
    }

    pub(super) fn end_with(
        &self,
        status: &mut JobStatus,
        state: JobState,
        problem: Option<JobProblem>,
        cleanup: Cleanup,
    ) -> Result<()> {
        if status.kind == JobKind::RestoreDatabase {
            // A failed handover can leave the starter behind the unit it just stopped.
            if status.step == JobStep::Starting {
                *status = self.read(&status.id)?.context("Missing job status")?;
                if status.state != JobState::Running {
                    return Ok(());
                }
            }
            // RestoringData is saved before the first login or copy.
            if matches!(status.step, JobStep::Starting | JobStep::ReadingBackup) {
                return self.record(status, state, problem);
            }
        }
        // Before the result: without one, this is tried again.
        if state != JobState::Succeeded {
            match (status.kind, status.database) {
                (JobKind::RestoreDatabase, program) => match program {
                    DatabaseKind::Postgresql => restore::clean(self.host, &status.id, cleanup),
                    _ => mysql::clean_failed(self.host, program, cleanup, &status.id),
                }
                .map_err(|_| anyhow!(Pending::Restore(program)))?,
                (_, DatabaseKind::Postgresql) => {}
                // An account that can only read is no reason to keep the result back.
                (_, program) => drop(mysql::clean_with(self.host, program, cleanup)),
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
        self.drop_taken(status, state);
        self.record(status, state, problem)
    }

    pub(super) fn record(&self, status: &mut JobStatus, state: JobState, problem: Option<JobProblem>) -> Result<()> {
        status.state = state;
        status.problem = problem;
        status.finished_at = Some(now().as_secs());
        self.write(status)
    }
}
